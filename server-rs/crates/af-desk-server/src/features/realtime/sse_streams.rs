use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use af_desk_db::{DbError, DeskDb, EventRecord};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONNECTION, CONTENT_TYPE};
use http::{Response, StatusCode};
use hyper::body::{Body, Frame};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;

use super::ws_hub::TerminalProgressGate;
use crate::approved_recall::{RecallProjectScope, recall_scope_unverified};
use crate::capability::ProbeCtx;
use crate::config::HostMode;
use crate::event_hub::EVENT_DRAIN_PAGE_SIZE;
use crate::http1::{BoxBody, BoxBodyError};
use crate::mobile_project_guard::read_scope;
use crate::mobile_project_scope::{
    ForeignOwners, filter_ephemeral_event_in_scope, filter_persisted_ws_event,
};
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_batch4::{Batch4HttpContext, Batch4HttpOutcome};
use crate::routes_wave0::{HostRuntimeState, json_error_opts};

/// Dual-namespace cursor separating monotonic `bot_run_events.rowid` from global `events.seq`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgUiCursor {
    pub run_rowid: i64,
    pub global_seq: i64,
}

/// Encodes a dual-namespace AG-UI SSE cursor (`r:<run_rowid>,g:<global_seq>`).
pub fn format_ag_ui_cursor(cursor: AgUiCursor) -> String {
    format!(
        "r:{},g:{}",
        cursor.run_rowid.max(0),
        cursor.global_seq.max(0)
    )
}

/// Encodes a global-namespace SSE cursor (`g:<global_seq>`).
pub fn format_global_cursor(global_seq: i64) -> String {
    format!("g:{}", global_seq.max(0))
}

/// Parses a namespaced (`r:<n>,g:<m>`, `r:<n>`, `run:<n>`, `g:<m>`, `global:<m>`) or bare
/// numeric global cursor without letting global `events.seq` clobber per-run cursors.
pub fn parse_namespaced_cursor(raw: &str) -> Option<(Option<i64>, Option<i64>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(bare_global) = trimmed.parse::<i64>() {
        return Some((None, Some(bare_global.max(0))));
    }

    let mut run_rowid: Option<i64> = None;
    let mut global_seq: Option<i64> = None;
    for part in trimmed.split(',') {
        let token = part.trim();
        if let Some(val) = token
            .strip_prefix("r:")
            .or_else(|| token.strip_prefix("run:"))
            && let Ok(parsed) = val.trim().parse::<i64>()
        {
            run_rowid = Some(run_rowid.unwrap_or(0).max(parsed.max(0)));
        } else if let Some(val) = token
            .strip_prefix("g:")
            .or_else(|| token.strip_prefix("global:"))
            && let Ok(parsed) = val.trim().parse::<i64>()
        {
            global_seq = Some(global_seq.unwrap_or(0).max(parsed.max(0)));
        }
    }

    if run_rowid.is_none() && global_seq.is_none() {
        None
    } else {
        Some((run_rowid, global_seq))
    }
}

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

fn format_sse_event(id: Option<&str>, event: Option<&str>, data: &Value) -> Bytes {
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

fn merge_cursor(cursor: &mut AgUiCursor, parsed: Option<(Option<i64>, Option<i64>)>) {
    if let Some((run_opt, global_opt)) = parsed {
        if let Some(r) = run_opt {
            cursor.run_rowid = cursor.run_rowid.max(r);
        }
        if let Some(g) = global_opt {
            cursor.global_seq = cursor.global_seq.max(g);
        }
    }
}

fn parse_ag_ui_params(ctx: &Batch4HttpContext<'_>) -> (bool, AgUiCursor) {
    let q = parse_query_map(ctx.raw_query);
    let once = q
        .get("once")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let mut cursor = AgUiCursor::default();
    if let Some(val) = q.get("afterRunSeq").and_then(|v| v.parse::<i64>().ok()) {
        cursor.run_rowid = cursor.run_rowid.max(val.max(0));
    }
    if let Some(val) = q.get("afterGlobalSeq").and_then(|v| v.parse::<i64>().ok()) {
        cursor.global_seq = cursor.global_seq.max(val.max(0));
    }
    if let Some(raw) = q.get("afterSeq") {
        merge_cursor(&mut cursor, parse_namespaced_cursor(raw));
    }
    if let Some(raw) = q.get("cursor") {
        merge_cursor(&mut cursor, parse_namespaced_cursor(raw));
    }
    if let Some(hdr) = ctx
        .headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
    {
        merge_cursor(&mut cursor, parse_namespaced_cursor(hdr));
    }
    (once, cursor)
}

fn parse_computer_params(ctx: &Batch4HttpContext<'_>) -> (bool, i64) {
    let (once, cursor) = parse_ag_ui_params(ctx);
    (once, cursor.global_seq)
}

fn event_matches_bot(ev: &EventRecord, target_bot: &str) -> bool {
    ev.payload
        .get("botId")
        .and_then(Value::as_str)
        .is_some_and(|bid| bid == target_bot)
}

async fn emit_resync_if_past_retention(
    tx: &mpsc::Sender<Bytes>,
    requested_global_seq: i64,
    min_seq: Option<i64>,
    head_seq: i64,
    namespace: &str,
) -> Result<(), ()> {
    if requested_global_seq > 0
        && let Some(min_available) = min_seq
        && min_available > requested_global_seq + 1
    {
        let payload = json!({
            "type": "RESYNC_REQUIRED",
            "reason": "retention_gap",
            "namespace": namespace,
            "requestedFromSeq": requested_global_seq,
            "minAvailableSeq": min_available,
            "headSeq": head_seq
        });
        tx.send(format_sse_event(None, Some("resync_required"), &payload))
            .await
            .map_err(|_| ())?;
    }
    Ok(())
}

struct AgUiTarget {
    db: Arc<DeskDb>,
    bot: String,
    scope: RecallProjectScope,
}

async fn drain_ag_ui_run_events(
    tx: &mpsc::Sender<Bytes>,
    target: &AgUiTarget,
    cursor: &mut AgUiCursor,
    up_to_rowid: i64,
) -> Result<(), ()> {
    while cursor.run_rowid < up_to_rowid {
        let since = cursor.run_rowid;
        let (bid, scope) = (target.bot.clone(), target.scope.clone());
        let Ok(rows) = run_db(&target.db, move |d| {
            let aliases = scope.aliases_in(d)?;
            let owners = ForeignOwners::new(d, &aliases, &scope);
            d.list_bot_run_events_in_range(&bid, since, up_to_rowid, EVENT_DRAIN_PAGE_SIZE)?
                .into_iter()
                .map(|ev| {
                    let is_visible = !scope.is_restricted() || !owners.named_in(&ev.payload)?;
                    Ok((ev, is_visible))
                })
                .collect::<Result<Vec<_>, DbError>>()
        })
        .await
        else {
            return Ok(());
        };
        if rows.is_empty() {
            cursor.run_rowid = up_to_rowid;
            break;
        }
        let page_len = rows.len();
        for (ev, is_visible) in rows {
            if ev.rowid <= cursor.run_rowid {
                continue;
            }
            if !is_visible {
                cursor.run_rowid = ev.rowid;
                continue;
            }
            let next_cursor = AgUiCursor {
                run_rowid: ev.rowid,
                global_seq: cursor.global_seq,
            };
            let id_str = format_ag_ui_cursor(next_cursor);
            let data = json!({
                "runRowId": ev.rowid,
                "runId": ev.run_id,
                "seq": ev.seq,
                "runSeq": ev.seq,
                "type": ev.event_type,
                "payload": ev.payload,
                "at": ev.at
            });
            tx.send(format_sse_event(Some(&id_str), Some(&ev.event_type), &data))
                .await
                .map_err(|_| ())?;
            cursor.run_rowid = ev.rowid;
        }
        if page_len < EVENT_DRAIN_PAGE_SIZE {
            cursor.run_rowid = cursor.run_rowid.max(up_to_rowid);
            break;
        }
        tokio::task::yield_now().await;
    }
    Ok(())
}

async fn drain_ag_ui_global_events(
    tx: &mpsc::Sender<Bytes>,
    target: &AgUiTarget,
    cursor: &mut AgUiCursor,
    progress_gate: &mut TerminalProgressGate,
    up_to_seq: i64,
    check_retention: bool,
) -> Result<(), ()> {
    if check_retention {
        let min_seq = run_db(&target.db, |d| d.min_event_seq())
            .await
            .ok()
            .flatten();
        emit_resync_if_past_retention(tx, cursor.global_seq, min_seq, up_to_seq, "global").await?;
    }

    while cursor.global_seq < up_to_seq {
        let since = cursor.global_seq;
        let (bid, scope) = (target.bot.clone(), target.scope.clone());
        let Ok(events) = run_db(&target.db, move |d| {
            let aliases = scope.aliases_in(d)?;
            let events = d.list_events_in_range(since, up_to_seq, EVENT_DRAIN_PAGE_SIZE)?;
            Ok(events
                .into_iter()
                .map(|mut ev| {
                    let is_visible = event_matches_bot(&ev, &bid)
                        && filter_persisted_ws_event(d, &aliases, &scope, &mut ev);
                    (ev, is_visible)
                })
                .collect::<Vec<_>>())
        })
        .await
        else {
            return Ok(());
        };
        if events.is_empty() {
            cursor.global_seq = up_to_seq;
            break;
        }
        let page_len = events.len();
        for (mut ev, is_visible) in events {
            if ev.seq <= cursor.global_seq {
                continue;
            }
            let next_cursor = AgUiCursor {
                run_rowid: cursor.run_rowid,
                global_seq: ev.seq,
            };
            if is_visible
                && af_desk_db::models::normalize_session_event_payload(
                    &ev.event_type,
                    &mut ev.payload,
                )
            {
                progress_gate.record_event(&ev.event_type, &ev.payload);
                let id_str = format_ag_ui_cursor(next_cursor);
                let frame = json!({
                    "type": "CUSTOM",
                    "name": ev.event_type,
                    "seq": ev.seq,
                    "value": ev.payload
                });
                tx.send(format_sse_event(Some(&id_str), Some("CUSTOM"), &frame))
                    .await
                    .map_err(|_| ())?;
            }
            cursor.global_seq = ev.seq;
        }
        if page_len < EVENT_DRAIN_PAGE_SIZE {
            cursor.global_seq = cursor.global_seq.max(up_to_seq);
            break;
        }
        tokio::task::yield_now().await;
    }
    Ok(())
}

async fn drain_ag_ui_to_current_heads(
    tx: &mpsc::Sender<Bytes>,
    target: &AgUiTarget,
    cursor: &mut AgUiCursor,
    progress_gate: &mut TerminalProgressGate,
    check_retention: bool,
) -> Result<(), ()> {
    let bid = target.bot.clone();
    let Ok((run_head, global_head)) = run_db(&target.db, move |d| {
        Ok((d.head_bot_run_event_rowid(&bid)?, d.head_seq()?))
    })
    .await
    else {
        return Ok(());
    };
    drain_ag_ui_run_events(tx, target, cursor, run_head).await?;
    drain_ag_ui_global_events(
        tx,
        target,
        cursor,
        progress_gate,
        global_head,
        check_retention,
    )
    .await
}

async fn drain_computer_global_events(
    tx: &mpsc::Sender<Bytes>,
    db: &Arc<DeskDb>,
    target_bot: &str,
    global_seq: &mut i64,
    up_to_seq: i64,
    check_retention: bool,
) -> Result<(), ()> {
    if check_retention {
        let min_seq = run_db(db, |d| d.min_event_seq()).await.ok().flatten();
        emit_resync_if_past_retention(tx, *global_seq, min_seq, up_to_seq, "global").await?;
    }

    while *global_seq < up_to_seq {
        let since = *global_seq;
        let Ok(events) = run_db(db, move |d| {
            d.list_events_in_range(since, up_to_seq, EVENT_DRAIN_PAGE_SIZE)
        })
        .await
        else {
            return Ok(());
        };
        if events.is_empty() {
            *global_seq = up_to_seq;
            break;
        }
        let page_len = events.len();
        for mut ev in events {
            if ev.seq <= *global_seq {
                continue;
            }
            if event_matches_bot(&ev, target_bot)
                && af_desk_db::models::normalize_session_event_payload(
                    &ev.event_type,
                    &mut ev.payload,
                )
            {
                let id_str = format_global_cursor(ev.seq);
                tx.send(format_sse_event(Some(&id_str), Some("status"), &ev.payload))
                    .await
                    .map_err(|_| ())?;
            }
            *global_seq = ev.seq;
        }
        if page_len < EVENT_DRAIN_PAGE_SIZE {
            *global_seq = (*global_seq).max(up_to_seq);
            break;
        }
        tokio::task::yield_now().await;
    }
    Ok(())
}

/// Streams AG-UI bot events with separated per-run/global cursors, subscribe-before-replay,
/// bounded pagination, and explicit `Lagged` DB re-sync.
pub async fn handle_ag_ui_stream(bot_id: &str, ctx: &Batch4HttpContext<'_>) -> Batch4HttpOutcome {
    let bid = bot_id.to_string();
    let direct_api = Arc::clone(&ctx.batch3.bot.direct_api);
    let scope = read_scope(&recall_scope_unverified());
    let bot_scope = scope.clone();
    let bot_res = run_db(ctx.db, move |db| {
        let bot =
            crate::bot_write_scope::with_effective_write_scope(db, &direct_api, db.get_bot(&bid)?)?;
        if !bot_scope.is_restricted() {
            return Ok(bot);
        }
        let mut answer = json!({ "bot": bot });
        let aliases = bot_scope.aliases_in(db)?;
        ForeignOwners::new(db, &aliases, &bot_scope).strip_response(&mut answer)?;
        Ok(answer["bot"].take())
    })
    .await;
    let bot = match bot_res {
        Ok(b) => b,
        Err(err) => {
            let dummy_host = HostRuntimeState::new(HostMode::Normal);
            let b1 = Batch1Context {
                grant: af_policy::ElevationGrant::Absent,
                actor: "anonymous",
                db: ctx.db,
                af_attach: None,
                data_dir: std::path::Path::new("."),
                version: ctx.version,
                started_at: std::time::Instant::now(),
                host_state: &dummy_host,
                model_discovery: None,
                usage_cache: None,
                csp_host: ctx.csp_host,
                skip_csp: ctx.skip_csp,
                host_mode: HostMode::Normal,
                raw_query: ctx.raw_query,
                capability_probe: ProbeCtx::default(),
                recall_scope: crate::approved_recall::recall_scope_unverified(),
                subagent_control: None,
                work_tasks: None,
                session: None,
            };
            return Batch4HttpOutcome::Buffered(db_error_response(err, &b1));
        }
    };

    let target_bot = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let (once, initial_cursor) = parse_ag_ui_params(ctx);
    let mut events_rx = ctx.realtime.subscribe();
    let mut ephemeral_rx = ctx.realtime.subscribe_ephemeral();
    let mut db_rx = ctx.realtime.db_notify_tx.subscribe();

    let bid_heads = target_bot.clone();
    let (run_head, global_head) = run_db(ctx.db, move |db| {
        Ok((db.head_bot_run_event_rowid(&bid_heads)?, db.head_seq()?))
    })
    .await
    .unwrap_or((0, 0));

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let target = AgUiTarget {
        db: Arc::clone(ctx.db),
        bot: target_bot,
        scope,
    };

    tokio::spawn(async move {
        let mut cursor = initial_cursor;
        let mut progress_gate = TerminalProgressGate::default();
        let snap = json!({
            "type": "STATE_SNAPSHOT",
            "snapshot": {
                "bot": bot,
                "afterSeq": initial_cursor.global_seq,
                "afterRunSeq": initial_cursor.run_rowid,
                "afterGlobalSeq": initial_cursor.global_seq,
                "asOfRunRowId": run_head,
                "asOfGlobalSeq": global_head
            }
        });
        if tx
            .send(format_sse_event(None, Some("STATE_SNAPSHOT"), &snap))
            .await
            .is_err()
        {
            return;
        }

        if drain_ag_ui_run_events(&tx, &target, &mut cursor, run_head)
            .await
            .is_err()
        {
            return;
        }
        if drain_ag_ui_global_events(
            &tx,
            &target,
            &mut cursor,
            &mut progress_gate,
            global_head,
            true,
        )
        .await
        .is_err()
        {
            return;
        }
        if once {
            return;
        }
        if drain_ag_ui_to_current_heads(&tx, &target, &mut cursor, &mut progress_gate, false)
            .await
            .is_err()
        {
            return;
        }

        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = ticker.tick() => {
                    if tx.send(Bytes::from_static(b": heartbeat\n\n")).await.is_err() {
                        break;
                    }
                }
                msg = events_rx.recv() => {
                    match msg {
                        Ok(mut ev) => {
                            if ev.seq <= cursor.global_seq {
                                continue;
                            }
                            if ev.seq > cursor.global_seq + 1 || target.scope.is_restricted() {
                                if drain_ag_ui_to_current_heads(
                                    &tx,
                                    &target,
                                    &mut cursor,
                                    &mut progress_gate,
                                    true,
                                )
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                                continue;
                            }
                            let next_cursor = AgUiCursor {
                                run_rowid: cursor.run_rowid,
                                global_seq: ev.seq,
                            };
                            if ev.bot_id.as_deref() == Some(target.bot.as_str())
                                && af_desk_db::models::normalize_session_event_payload(
                                    &ev.event_type,
                                    &mut ev.payload,
                                )
                            {
                                progress_gate.record_event(&ev.event_type, &ev.payload);
                                let id_str = format_ag_ui_cursor(next_cursor);
                                let frame = json!({
                                    "type": "CUSTOM",
                                    "name": ev.event_type,
                                    "seq": ev.seq,
                                    "value": ev.payload
                                });
                                if tx
                                    .send(format_sse_event(Some(&id_str), Some("CUSTOM"), &frame))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            cursor.global_seq = ev.seq;
                        }
                        Err(RecvError::Lagged(_)) => {
                            if drain_ag_ui_to_current_heads(
                                &tx,
                                &target,
                                &mut cursor,
                                &mut progress_gate,
                                true,
                            )
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                ephemeral = ephemeral_rx.recv() => {
                    match ephemeral {
                        Ok(mut ev) => {
                            if ev.bot_id.as_deref() != Some(target.bot.as_str())
                                || !filter_ephemeral_event_in_scope(
                                    &target.db,
                                    &target.scope,
                                    &mut ev,
                                )
                                .await
                            {
                                continue;
                            }
                            if !af_desk_db::models::normalize_session_event_payload(
                                &ev.event_type,
                                &mut ev.payload,
                            ) {
                                continue;
                            }
                            if progress_gate.should_drop_ephemeral(&ev.event_type, &ev.payload) {
                                continue;
                            }
                            let frame = json!({
                                "type": "CUSTOM",
                                "name": ev.event_type,
                                "seq": cursor.global_seq.max(0),
                                "value": ev.payload
                            });
                            if tx
                                .send(format_sse_event(None, Some("CUSTOM"), &frame))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            if drain_ag_ui_to_current_heads(
                                &tx,
                                &target,
                                &mut cursor,
                                &mut progress_gate,
                                true,
                            )
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                notify = db_rx.recv() => {
                    match notify {
                        Ok(()) => {
                            if drain_ag_ui_to_current_heads(
                                &tx,
                                &target,
                                &mut cursor,
                                &mut progress_gate,
                                false,
                            )
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            if drain_ag_ui_to_current_heads(
                                &tx,
                                &target,
                                &mut cursor,
                                &mut progress_gate,
                                true,
                            )
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    build_sse_response(rx)
}

/// Streams bot computer status SSE events with live DB state, subscribe-before-replay,
/// paginated catchup, and explicit `Lagged` DB recovery.
pub async fn handle_computer_stream(
    bot_id: &str,
    ctx: &Batch4HttpContext<'_>,
) -> Batch4HttpOutcome {
    let bid = bot_id.to_string();
    let bot = match run_db(ctx.db, move |db| db.get_bot(&bid)).await {
        Ok(bot) => bot,
        Err(_) => {
            return Batch4HttpOutcome::Buffered(json_error_opts(
                StatusCode::NOT_FOUND,
                "bot_not_found",
                &format!("Bot {bot_id} not found"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
    };

    let target_bot = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let (once, initial_global_seq) = parse_computer_params(ctx);
    let mut events_rx = ctx.realtime.subscribe();
    let mut db_rx = ctx.realtime.db_notify_tx.subscribe();
    let mut computer_rx = ctx.computer_use.subscribe_updates();

    let (global_head, global_estop) =
        run_db(ctx.db, |db| Ok((db.head_seq()?, db.is_estop_active()?)))
            .await
            .unwrap_or((0, true));

    let bot_state = bot
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("active")
        .to_string();
    let effective_estop = global_estop || bot_state == "estopped";
    let initial_snapshot = ctx
        .computer_use
        .bot_stream_snapshot(&target_bot, effective_estop);
    let computer_state = if effective_estop {
        "estopped".to_string()
    } else if initial_snapshot.takeover_state != "idle" {
        initial_snapshot.takeover_state.clone()
    } else if bot_state == "active" {
        "idle".to_string()
    } else {
        bot_state.clone()
    };

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let db = Arc::clone(ctx.db);
    let computer_use = Arc::clone(ctx.computer_use);

    tokio::spawn(async move {
        let mut global_seq = initial_global_seq;
        let initial = json!({
            "type": "status",
            "botId": target_bot,
            "computerState": computer_state,
            "takeoverState": initial_snapshot.takeover_state,
            "arbiterOwner": initial_snapshot.arbiter_owner,
            "activeApp": initial_snapshot.active_app,
            "helperAvailable": initial_snapshot.helper_available,
            "lastActionSummary": initial_snapshot.last_action_summary,
            "estop": effective_estop,
            "estopped": initial_snapshot.estopped,
            "afterSeq": initial_global_seq,
            "asOfSeq": global_head
        });
        if tx
            .send(format_sse_event(None, Some("status"), &initial))
            .await
            .is_err()
        {
            return;
        }

        if drain_computer_global_events(&tx, &db, &target_bot, &mut global_seq, global_head, true)
            .await
            .is_err()
        {
            return;
        }
        if once {
            return;
        }

        let current_head = run_db(&db, |d| d.head_seq()).await.unwrap_or(global_seq);
        if drain_computer_global_events(&tx, &db, &target_bot, &mut global_seq, current_head, false)
            .await
            .is_err()
        {
            return;
        }

        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = ticker.tick() => {
                    if tx.send(Bytes::from_static(b": heartbeat\n\n")).await.is_err() {
                        break;
                    }
                }
                msg = events_rx.recv() => {
                    match msg {
                        Ok(ev) => {
                            if ev.seq <= global_seq {
                                continue;
                            }
                            if ev.seq > global_seq + 1 {
                                let head = run_db(&db, |d| d.head_seq()).await.unwrap_or(ev.seq);
                                if drain_computer_global_events(
                                    &tx,
                                    &db,
                                    &target_bot,
                                    &mut global_seq,
                                    head,
                                    true,
                                )
                                .await
                                .is_err()
                                {
                                    break;
                                }
                                continue;
                            }
                            if ev.bot_id.as_deref() == Some(target_bot.as_str()) {
                                let mut payload = ev.payload;
                                if af_desk_db::models::normalize_session_event_payload(
                                    &ev.event_type,
                                    &mut payload,
                                ) {
                                    let id_str = format_global_cursor(ev.seq);
                                    if tx
                                        .send(format_sse_event(
                                            Some(&id_str),
                                            Some("status"),
                                            &payload,
                                        ))
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                            global_seq = ev.seq;
                        }
                        Err(RecvError::Lagged(_)) => {
                            let head = run_db(&db, |d| d.head_seq()).await.unwrap_or(global_seq);
                            if drain_computer_global_events(
                                &tx,
                                &db,
                                &target_bot,
                                &mut global_seq,
                                head,
                                true,
                            )
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                update = computer_rx.recv() => {
                    match update {
                        Ok(upd) => {
                            if upd.bot_id.is_none() || upd.bot_id.as_deref() == Some(target_bot.as_str()) {
                                let live_estop = run_db(&db, |d| d.is_estop_active())
                                    .await
                                    .unwrap_or(true);
                                let effective = live_estop || upd.estopped;
                                let snap = computer_use.bot_stream_snapshot(&target_bot, effective);
                                let state_str = if effective {
                                    "estopped".to_string()
                                } else {
                                    snap.takeover_state.clone()
                                };
                                let payload = json!({
                                    "type": "status",
                                    "botId": target_bot,
                                    "computerState": state_str,
                                    "takeoverState": snap.takeover_state,
                                    "arbiterOwner": snap.arbiter_owner,
                                    "activeApp": snap.active_app,
                                    "helperAvailable": snap.helper_available,
                                    "lastActionSummary": snap.last_action_summary,
                                    "estop": effective,
                                    "estopped": snap.estopped,
                                    "afterSeq": global_seq,
                                    "asOfSeq": global_seq
                                });
                                if tx
                                    .send(format_sse_event(None, Some("status"), &payload))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            let live_estop = run_db(&db, |d| d.is_estop_active())
                                .await
                                .unwrap_or(true);
                            let snap = computer_use.bot_stream_snapshot(&target_bot, live_estop);
                            let state_str = if live_estop {
                                "estopped".to_string()
                            } else {
                                snap.takeover_state.clone()
                            };
                            let payload = json!({
                                "type": "status",
                                "botId": target_bot,
                                "computerState": state_str,
                                "takeoverState": snap.takeover_state,
                                "arbiterOwner": snap.arbiter_owner,
                                "activeApp": snap.active_app,
                                "helperAvailable": snap.helper_available,
                                "lastActionSummary": snap.last_action_summary,
                                "estop": live_estop,
                                "estopped": snap.estopped,
                                "afterSeq": global_seq,
                                "asOfSeq": global_seq
                            });
                            if tx
                                .send(format_sse_event(None, Some("status"), &payload))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                notify = db_rx.recv() => {
                    match notify {
                        Ok(()) => {
                            let head = run_db(&db, |d| d.head_seq()).await.unwrap_or(global_seq);
                            if drain_computer_global_events(
                                &tx,
                                &db,
                                &target_bot,
                                &mut global_seq,
                                head,
                                false,
                            )
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            let head = run_db(&db, |d| d.head_seq()).await.unwrap_or(global_seq);
                            if drain_computer_global_events(
                                &tx,
                                &db,
                                &target_bot,
                                &mut global_seq,
                                head,
                                true,
                            )
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    build_sse_response(rx)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use af_desk_db::DeskDb;
    use http::HeaderMap;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use super::{
        AgUiCursor, format_ag_ui_cursor, format_global_cursor, handle_ag_ui_stream,
        parse_namespaced_cursor,
    };
    use crate::approved_recall::RecallProjectScope;
    use crate::computer_use::ComputerUseManager;
    use crate::event_hub::{Batch4State, sync_db_events_and_notify};
    use crate::mobile_project_guard::with_request_scope;
    use crate::routes_batch4::{Batch4HttpContext, Batch4HttpOutcome};

    #[test]
    fn namespaced_cursors_keep_run_and_global_namespaces_isolated() {
        let encoded = format_ag_ui_cursor(AgUiCursor {
            run_rowid: 12,
            global_seq: 900,
        });
        assert_eq!(encoded, "r:12,g:900");
        assert_eq!(
            parse_namespaced_cursor(&encoded),
            Some((Some(12), Some(900)))
        );

        assert_eq!(parse_namespaced_cursor("500"), Some((None, Some(500))));
        assert_eq!(parse_namespaced_cursor("r:7"), Some((Some(7), None)));
        assert_eq!(parse_namespaced_cursor("run:9"), Some((Some(9), None)));
        assert_eq!(
            parse_namespaced_cursor(&format_global_cursor(42)),
            Some((None, Some(42)))
        );
        assert_eq!(parse_namespaced_cursor("   "), None);
        assert_eq!(parse_namespaced_cursor("invalid"), None);
    }

    #[tokio::test]
    async fn ag_ui_stream_forwards_bot_progress_isolates_other_bots_and_gates_terminal_messages() {
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("open in-memory db"));
        db.create_bot(&json!({
            "botId": "bot-sse-a",
            "slug": "bot-sse-a",
            "displayName": "Bot A",
            "kind": "specialist",
            "role": "tester"
        }))
        .expect("create bot A");
        db.append_event(
            None,
            "bot.chat.message",
            &json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-done-1",
                "phase": "done",
                "isFinal": true,
                "contentRevision": 1
            }),
        )
        .expect("append terminal event");

        let realtime = Arc::new(Batch4State::default());
        let computer_use = Arc::new(ComputerUseManager::new());
        let headers = HeaderMap::new();
        let batch3 = crate::routes_batch3::Batch3State::default();
        let ctx = Batch4HttpContext {
            db: &db,
            realtime: &realtime,
            computer_use: &computer_use,
            batch3: &batch3,
            data_dir: None,
            install_token: "test",
            version: "0.7.10",
            csp_host: None,
            skip_csp: false,
            raw_query: None,
            headers: &headers,
            body: &[],
        };
        let Batch4HttpOutcome::Streaming(resp) = with_request_scope(
            RecallProjectScope::Unrestricted,
            handle_ag_ui_stream("bot-sse-a", &ctx),
        )
        .await
        else {
            panic!("expected streaming SSE response");
        };
        let mut body = resp.into_body();
        let mut collected = String::new();
        while !collected.contains("msg-done-1") {
            let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
                .await
                .expect("initial sse frame timeout")
                .expect("initial sse stream")
                .expect("initial sse ok");
            collected
                .push_str(std::str::from_utf8(frame.data_ref().expect("bytes")).expect("utf8"));
        }
        assert!(collected.contains("event: STATE_SNAPSHOT"));
        assert!(collected.contains("msg-done-1"));

        realtime.publish_ephemeral_event(
            "bot.chat.progress",
            Some("bot-sse-other".to_string()),
            None,
            json!({
                "botId": "bot-sse-other",
                "conversationId": "conv-other",
                "messageId": "msg-other-1",
                "phase": "single",
                "label": "Other bot progress"
            }),
        );
        realtime.publish_ephemeral_event(
            "bot.chat.progress",
            Some("bot-sse-a".to_string()),
            None,
            json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-done-1",
                "phase": "single",
                "label": "Stale progress after done"
            }),
        );
        realtime.publish_ephemeral_event(
            "bot.chat.progress",
            Some("bot-sse-a".to_string()),
            None,
            json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-live-2",
                "phase": "single",
                "label": "Active progress"
            }),
        );

        let live_frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("live progress timeout")
            .expect("live progress stream")
            .expect("live progress ok");
        let live_text =
            std::str::from_utf8(live_frame.data_ref().expect("live bytes")).expect("utf8");
        assert!(live_text.contains("event: CUSTOM"));
        assert!(!live_text.contains("id: "));
        let data_line = live_text
            .lines()
            .find_map(|line| line.strip_prefix("data:"))
            .expect("data line");
        let parsed: Value = serde_json::from_str(data_line.trim()).expect("parse custom frame");
        assert_eq!(parsed["type"], "CUSTOM");
        assert_eq!(parsed["name"], "bot.chat.progress");
        assert_eq!(parsed["value"]["messageId"], "msg-live-2");
        assert_eq!(parsed["value"]["label"], "Active progress");

        db.append_event(
            None,
            "bot.chat.message",
            &json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-live-2",
                "phase": "done",
                "isFinal": true,
                "contentRevision": 1
            }),
        )
        .expect("append second terminal event");
        sync_db_events_and_notify(&db, &realtime).await;

        let done_frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("done frame timeout")
            .expect("done frame stream")
            .expect("done frame ok");
        let done_text =
            std::str::from_utf8(done_frame.data_ref().expect("done bytes")).expect("utf8");
        assert!(done_text.contains("id: "));
        assert!(done_text.contains("msg-live-2"));

        realtime.publish_ephemeral_event(
            "bot.chat.progress",
            Some("bot-sse-a".to_string()),
            None,
            json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-live-2",
                "phase": "single",
                "label": "Late progress after live done"
            }),
        );
        realtime.publish_ephemeral_event(
            "bot.chat.progress",
            Some("bot-sse-a".to_string()),
            None,
            json!({
                "botId": "bot-sse-a",
                "conversationId": "conv-a",
                "messageId": "msg-live-3",
                "phase": "single",
                "label": "Third message progress"
            }),
        );

        let third_frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("third progress timeout")
            .expect("third progress stream")
            .expect("third progress ok");
        let third_text =
            std::str::from_utf8(third_frame.data_ref().expect("third bytes")).expect("utf8");
        assert!(third_text.contains("msg-live-3"));
        assert!(!third_text.contains("msg-live-2"));
    }
}
