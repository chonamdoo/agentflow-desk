use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_desk_db::{DeskDb, EventRecord, normalize_provider_id};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::agy_account::resolve_user_home_dir;
use crate::event_hub::{Batch4State, EVENT_DRAIN_PAGE_SIZE};
use crate::providers::SupportedProvider;
use crate::routes_batch1::{parse_query_map, run_db};

const MAX_TRACKED_TERMINAL_IDS: usize = 512;
const WS_RECONCILE_INTERVAL: Duration = Duration::from_secs(1);

const TERMINAL_ROOM_STATES: [&str; 4] = ["COMPLETED", "HALTED_LOOP", "HALTED_BUDGET", "ESTOPPED"];

fn room_chain_id(payload: &Value) -> Option<&str> {
    payload
        .get("chainId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            payload
                .get("activeChainId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
}

#[derive(Default)]
struct BoundedIdSet {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl BoundedIdSet {
    fn insert(&mut self, id: String) {
        if self.set.insert(id.clone()) {
            self.order.push_back(id);
            while self.order.len() > MAX_TRACKED_TERMINAL_IDS {
                if let Some(oldest) = self.order.pop_front() {
                    self.set.remove(&oldest);
                }
            }
        }
    }

    fn contains(&self, id: &str) -> bool {
        self.set.contains(id)
    }
}

#[derive(Default)]
pub(super) struct TerminalProgressGate {
    terminal_turns: BoundedIdSet,
    terminal_bot_messages: BoundedIdSet,
    terminal_room_chains: BoundedIdSet,
}

impl TerminalProgressGate {
    pub(super) fn record_event(&mut self, event_type: &str, payload: &Value) {
        match event_type {
            "agent.turn.completed" | "agent.turn.failed" | "agent.turn.cancelled" => {
                if let Some(turn_id) = payload
                    .get("turnId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.terminal_turns.insert(turn_id.to_string());
                }
            }
            "bot.chat.message" => {
                let is_terminal = matches!(
                    payload.get("phase").and_then(Value::as_str),
                    Some("done" | "failed")
                );
                if is_terminal
                    && let Some(msg_id) = payload
                        .get("messageId")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                {
                    self.terminal_bot_messages.insert(msg_id.to_string());
                }
            }
            "room.completed"
            | "room.chain_completed"
            | "room.halted_loop"
            | "room.halted_budget"
            | "room.halted"
            | "room.chain_cancelled" => {
                if let Some(chain_id) = room_chain_id(payload) {
                    self.terminal_room_chains.insert(chain_id.to_string());
                }
            }
            "room.updated" => {
                let is_terminal = payload
                    .get("state")
                    .and_then(Value::as_str)
                    .is_some_and(|state| TERMINAL_ROOM_STATES.contains(&state));
                if is_terminal && let Some(chain_id) = room_chain_id(payload) {
                    self.terminal_room_chains.insert(chain_id.to_string());
                }
            }
            _ => {}
        }
    }

    pub(super) fn record_persisted(&mut self, events: &[EventRecord]) {
        for ev in events {
            self.record_event(&ev.event_type, &ev.payload);
        }
    }

    pub(super) fn should_drop_ephemeral(&self, event_type: &str, payload: &Value) -> bool {
        match event_type {
            "agent.turn.progress" => payload
                .get("turnId")
                .and_then(Value::as_str)
                .is_some_and(|turn_id| self.terminal_turns.contains(turn_id)),
            "bot.chat.progress" => payload
                .get("messageId")
                .and_then(Value::as_str)
                .is_some_and(|msg_id| self.terminal_bot_messages.contains(msg_id)),
            "room.progress" => room_chain_id(payload)
                .is_some_and(|chain_id| self.terminal_room_chains.contains(chain_id)),
            _ => false,
        }
    }
}

pub struct SocketContext {
    pub data_dir: Option<PathBuf>,
    pub personal: Option<crate::personal_access::PersonalSocket>,
    pub subagent_control: Option<Arc<crate::subagent_control::WsSubagentControl>>,
    pub project_scope: crate::approved_recall::RecallProjectScope,
    pub(crate) viewer: crate::mobile_project_scope::WsEventViewer,
}

pub async fn serve_socket(
    path: String,
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    server_version: String,
    raw_query: Option<String>,
    socket: SocketContext,
) {
    match path.as_str() {
        "/ws" => {
            run_main_ws(ws, db, realtime, server_version, socket, None).await;
        }
        "/ws/pty" => {
            super::pty_session::run_pty_ws(ws, db, realtime, raw_query, socket.data_dir).await
        }
        _ => {
            let _ = ws.close(None).await;
        }
    }
}

pub(crate) async fn serve_main_ws_io<S>(
    ws: &mut WebSocketStream<S>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    server_version: String,
    socket: SocketContext,
    initial_from_seq: Option<i64>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send,
{
    run_main_ws(ws, db, realtime, server_version, socket, initial_from_seq).await;
}

struct DrainWsContext<'a> {
    db: &'a Arc<DeskDb>,
    data_dir: Option<&'a PathBuf>,
    subagent_control: Option<&'a Arc<crate::subagent_control::WsSubagentControl>>,
    project_scope: &'a crate::approved_recall::RecallProjectScope,
    viewer: crate::mobile_project_scope::WsEventViewer,
}

async fn drain_ws_events_to_head<S>(
    ws: &mut WebSocketStream<S>,
    ctx: &DrainWsContext<'_>,
    cursor_seq: &mut i64,
    progress_gate: &mut TerminalProgressGate,
    is_replay: bool,
    window_hint: Option<(i64, Option<i64>)>,
) -> Result<(), ()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send,
{
    let (target, min_seq) = if let Some((hint_target, hint_min)) = window_hint
        && hint_target >= *cursor_seq
    {
        (hint_target, hint_min)
    } else {
        let Ok(pair) = run_db(ctx.db, |d| Ok((d.head_seq()?, d.min_event_seq()?))).await else {
            return Ok(());
        };
        pair
    };

    if *cursor_seq > target {
        let resync = json!({
            "type": "resync",
            "reason": "server_restarted",
            "seq": target,
            "requestedFromSeq": *cursor_seq,
            "headSeq": target
        });
        if ws
            .send(Message::Text(resync.to_string().into()))
            .await
            .is_err()
        {
            return Err(());
        }
        *cursor_seq = target;
        return Ok(());
    }

    if *cursor_seq > 0
        && let Some(min_available) = min_seq
        && min_available > *cursor_seq + 1
    {
        let resync = json!({
            "type": "resync",
            "reason": "gap",
            "seq": target,
            "requestedFromSeq": *cursor_seq,
            "minAvailableSeq": min_available,
            "headSeq": target
        });
        if ws
            .send(Message::Text(resync.to_string().into()))
            .await
            .is_err()
        {
            return Err(());
        }
    }

    while *cursor_seq < target {
        let since = *cursor_seq;
        let drain_data_dir = ctx.data_dir.cloned();
        let drain_subagent_control = ctx.subagent_control.cloned();
        let drain_scope = ctx.project_scope.clone();
        let drain_viewer = ctx.viewer;
        let (events, last_raw_seq, page_len) = match run_db(ctx.db, move |d| {
            let mut events = d.list_events_in_range(since, target, EVENT_DRAIN_PAGE_SIZE)?;
            let page_len = events.len();
            let last_raw_seq = events.last().map(|ev| ev.seq);
            let aliases = std::cell::OnceCell::new();
            if drain_viewer.needs_event_filter(&drain_scope) {
                let no_aliases;
                let view = if drain_scope.is_restricted() {
                    crate::features::read_api::registry::Registry::cached_aliases(d, &aliases)?
                } else {
                    no_aliases = drain_scope.aliases_in(d)?;
                    &no_aliases
                };
                events.retain_mut(|ev| {
                    crate::mobile_project_scope::filter_persisted_ws_event_for_viewer(
                        d,
                        view,
                        &drain_scope,
                        drain_viewer,
                        ev,
                    )
                });
            }
            if events
                .iter()
                .any(|ev| ev.event_type == "session.todo_plan.changed")
            {
                let settings_res = drain_data_dir
                    .as_deref()
                    .map(af_desk_db::settings::try_read_settings_json);
                let mut todo_read_cache: std::collections::HashMap<String, bool> =
                    std::collections::HashMap::new();
                events.retain(|ev| {
                    if ev.event_type != "session.todo_plan.changed" {
                        return true;
                    }
                    let Some(Ok(settings)) = settings_res.as_ref() else {
                        return false;
                    };
                    let Some(sid) = ev
                        .session_id
                        .as_deref()
                        .or_else(|| ev.payload.get("sessionId").and_then(Value::as_str))
                    else {
                        return false;
                    };
                    if let Some(&allowed) = todo_read_cache.get(sid) {
                        return allowed;
                    }
                    let allowed = d
                        .get_session(sid)
                        .ok()
                        .filter(|s| s.validate_wire_role().is_ok())
                        .is_some_and(|session| {
                            crate::session_todos::session_allows_todo_reads_with_settings(
                                d,
                                settings,
                                "mobile:readonly",
                                &session,
                            )
                        });
                    todo_read_cache.insert(sid.to_string(), allowed);
                    allowed
                });
            }
            crate::subagent_control::SubagentControlCoordinator::enrich_ws_events(
                d,
                drain_data_dir.as_deref(),
                &aliases,
                &mut events,
                drain_subagent_control.as_deref(),
                is_replay,
            )?;
            if let Some(dir) = drain_data_dir.as_deref() {
                crate::policy_shadow::enrich_session_events_effective_autonomy(
                    d,
                    dir,
                    &mut events,
                    is_replay,
                );
            }
            for ev in &mut events {
                if ev.event_type == "session.updated"
                    && let Some(session_obj) = ev.payload.get_mut("session")
                {
                    let sid = session_obj
                        .get("id")
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    if let Some(sid) = sid {
                        if let Some(existing) = session_obj.get_mut("contextHandoff") {
                            if !drain_viewer.owner {
                                af_desk_db::context_handoff::redact_context_handoff_value_for_non_owner(
                                    existing,
                                );
                            }
                        } else {
                            let _ = d.enrich_session_value_context_handoff(
                                &sid,
                                session_obj,
                                drain_viewer.owner,
                            );
                        }
                        if session_obj
                            .get(af_desk_db::pm_wake::PM_PENDING_WAKE_COUNT_FIELD)
                            .is_none()
                        {
                            let _ = d.enrich_session_value_pm_pending_wake(&sid, session_obj);
                        }
                    }
                } else if ev.event_type == "agent.item.completed"
                    && !drain_viewer.owner
                    && let Some(item_obj) = ev.payload.get_mut("item")
                {
                    af_desk_db::context_handoff::redact_context_handoff_item_for_non_owner(
                        item_obj,
                    );
                }
            }
            crate::features::read_api::registry::Registry::events_with_aliases(
                d,
                &mut events,
                &aliases,
            )?;
            Ok((events, last_raw_seq, page_len))
        })
        .await
        {
            Ok(batch) => batch,
            Err(err) => {
                eprintln!("WS event drain failed at {since}: {err}");
                let frame = json!({
                    "type": "resync", "reason": "gap", "seq": target,
                    "requestedFromSeq": since, "headSeq": target
                });
                ws.send(Message::Text(frame.to_string().into()))
                    .await
                    .map_err(|_| ())?;
                return Err(());
            }
        };
        if page_len == 0 {
            *cursor_seq = target;
            break;
        }
        let deduped: Vec<EventRecord> = events.into_iter().filter(|ev| ev.seq > since).collect();
        let mut visible = Vec::with_capacity(deduped.len());
        for mut ev in deduped {
            if af_desk_db::models::normalize_session_event_payload(&ev.event_type, &mut ev.payload)
            {
                visible.push(ev);
            }
        }
        if !visible.is_empty() {
            progress_gate.record_persisted(&visible);
            let frame = json!({
                "type": "events",
                "events": visible
            });
            if ws
                .send(Message::Text(frame.to_string().into()))
                .await
                .is_err()
            {
                return Err(());
            }
        }
        if let Some(last_seq) = last_raw_seq {
            *cursor_seq = (*cursor_seq).max(last_seq);
        }
        if page_len < EVENT_DRAIN_PAGE_SIZE {
            *cursor_seq = (*cursor_seq).max(target);
            break;
        }
        tokio::task::yield_now().await;
    }

    Ok(())
}

async fn run_main_ws<S>(
    ws: &mut WebSocketStream<S>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    server_version: String,
    socket: SocketContext,
    initial_from_seq: Option<i64>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send,
{
    let SocketContext {
        data_dir,
        mut personal,
        subagent_control,
        project_scope,
        viewer,
    } = socket;
    let mut db_rx = realtime.db_notify_tx.subscribe();
    let mut ephemeral_rx = realtime.subscribe_ephemeral();
    let mut frame_rx = realtime.subscribe_frames();
    let mut personal_capability_rx = realtime.subscribe_personal_capability_changed();
    let Ok(head_seq) = run_db(&db, |d| d.head_seq()).await else {
        return;
    };
    let mut welcome = json!({
        "type": "hello",
        "protocolVersion": 1,
        "serverVersion": server_version,
        "seq": head_seq
    });
    if let Some(ctrl) = subagent_control.as_ref()
        && let Some(obj) = welcome.as_object_mut()
    {
        obj.insert(
            "connectionId".to_string(),
            Value::String(ctrl.connection_id().to_string()),
        );
    }
    if ws
        .send(Message::Text(welcome.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let mut cursor_seq = head_seq;
    let mut progress_gate = TerminalProgressGate::default();
    let explicit_reconcile_interval = realtime.ws_reconcile_interval();
    let explicit_reconcile = explicit_reconcile_interval.is_some();
    let reconcile_interval = explicit_reconcile_interval.unwrap_or(WS_RECONCILE_INTERVAL);
    let mut reconcile_ticker = tokio::time::interval(reconcile_interval);
    reconcile_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    reconcile_ticker.tick().await;

    let drain_ctx = DrainWsContext {
        db: &db,
        data_dir: data_dir.as_ref(),
        subagent_control: subagent_control.as_ref(),
        project_scope: &project_scope,
        viewer,
    };

    if let Some(from_seq) = initial_from_seq {
        cursor_seq = from_seq.max(0);
        if drain_ws_events_to_head(
            ws,
            &drain_ctx,
            &mut cursor_seq,
            &mut progress_gate,
            true,
            None,
        )
        .await
        .is_err()
        {
            return;
        }
    }

    loop {
        tokio::select! {
            changed = personal_capability_rx.recv() => {
                match changed {
                    Ok(()) | Err(RecvError::Lagged(_)) => {
                        let frame = json!({
                            "type": "events",
                            "events": [{
                                "seq": cursor_seq.max(0),
                                "type": "personal_assist.capability_changed",
                                "payload": {},
                                "sessionId": null,
                                "ts": chrono::Utc::now().timestamp_millis()
                            }]
                        });
                        if ws.send(Message::Text(frame.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            private = crate::personal_access::PersonalSocket::receive(&mut personal) => {
                use futures_util::Sink;
                use std::pin::Pin;
                let (Some(socket), Some(notice)) = (personal.as_ref(), private) else {
                    break;
                };
                if std::future::poll_fn(|cx| Pin::new(&mut *ws).poll_ready(cx)).await.is_err() {
                    break;
                }
                let result = socket.deliver(&db, notice, |kind| {
                    let frame = json!({
                        "type":"events",
                        "events":[{
                            "seq":cursor_seq.max(0), "type":kind, "payload":{},
                            "sessionId":null, "ts":chrono::Utc::now().timestamp_millis()
                        }]
                    });
                    Pin::new(&mut *ws).start_send(Message::Text(frame.to_string().into())).is_ok()
                });
                if let Some(sent) = result
                    && (!sent || ws.flush().await.is_err())
                {
                    break;
                }
            }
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
                            if drain_ws_events_to_head(
                                ws,
                                &drain_ctx,
                                &mut cursor_seq,
                                &mut progress_gate,
                                true,
                                None,
                            )
                            .await
                            .is_err()
                            {
                                break;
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
                    Ok(()) => {
                        let hint = realtime
                            .last_event_window()
                            .filter(|(target, _)| *target > cursor_seq);
                        if drain_ws_events_to_head(
                            ws,
                            &drain_ctx,
                            &mut cursor_seq,
                            &mut progress_gate,
                            false,
                            hint,
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if drain_ws_events_to_head(
                            ws,
                            &drain_ctx,
                            &mut cursor_seq,
                            &mut progress_gate,
                            false,
                            None,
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
                        if !af_desk_db::models::normalize_session_event_payload(
                            &ev.event_type,
                            &mut ev.payload,
                        ) {
                            continue;
                        }
                        if progress_gate.should_drop_ephemeral(&ev.event_type, &ev.payload) {
                            continue;
                        }
                        if !crate::mobile_project_scope::filter_ephemeral_event_in_scope_for_viewer(
                            &db,
                            &project_scope,
                            viewer,
                            &mut ev,
                        )
                        .await
                        {
                            continue;
                        }
                        let frame = json!({
                            "type": "events",
                            "events": [{
                                "seq": cursor_seq.max(0),
                                "sessionId": ev.session_id,
                                "type": ev.event_type,
                                "payload": ev.payload,
                                "ts": ev.ts
                            }]
                        });
                        if ws.send(Message::Text(frame.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if drain_ws_events_to_head(
                            ws,
                            &drain_ctx,
                            &mut cursor_seq,
                            &mut progress_gate,
                            true,
                            None,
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
            frame = frame_rx.recv() => {
                match frame {
                    Ok(text) => {
                        let outbound = if project_scope.is_restricted() {
                            let check_scope = project_scope.clone();
                            let raw = text.to_string();
                            run_db(&db, move |d| {
                                let aliases =
                                    crate::features::read_api::registry::Registry::aliases(d)?;
                                Ok(crate::mobile_project_scope::filter_raw_ws_frame(
                                    d,
                                    &aliases,
                                    &check_scope,
                                    &raw,
                                ))
                            })
                            .await
                            .ok()
                            .flatten()
                        } else {
                            Some(text.to_string())
                        };
                        if let Some(payload) = outbound
                            && ws.send(Message::Text(payload.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        let resync = json!({
                            "type": "resync",
                            "reason": "too_far_behind",
                            "seq": cursor_seq.max(0),
                        });
                        if ws.send(Message::Text(resync.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = reconcile_ticker.tick() => {
                let last_seq = realtime.last_broadcast_seq.load(Ordering::Acquire);
                let known_diff = last_seq != cursor_seq;
                if explicit_reconcile || known_diff {
                    let hint = if explicit_reconcile || last_seq < cursor_seq {
                        None
                    } else {
                        realtime
                            .last_event_window()
                            .filter(|(target, _)| *target > cursor_seq)
                    };
                    if drain_ws_events_to_head(
                        ws,
                        &drain_ctx,
                        &mut cursor_seq,
                        &mut progress_gate,
                        false,
                        hint,
                    )
                    .await
                    .is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
}

pub(super) async fn resolve_pty_ready_payload(
    db: &Arc<DeskDb>,
    raw_query: Option<&str>,
    data_dir: Option<&PathBuf>,
    cols: u16,
    rows: u16,
) -> Value {
    let q = parse_query_map(raw_query);
    let requested_provider_enum = q
        .get("provider")
        .and_then(|s| SupportedProvider::from_id(s).ok());
    let requested_provider = requested_provider_enum
        .map(|p| p.id().to_string())
        .or_else(|| {
            q.get("provider")
                .map(|s| normalize_provider_id(s).to_string())
                .filter(|s| !s.is_empty())
        });
    let requested_account_id = q
        .get("accountId")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let accounts = run_db(db, |d| d.list_provider_accounts())
        .await
        .unwrap_or_default();
    let enabled_accounts: Vec<&Value> = accounts
        .iter()
        .filter(|acc| acc.get("enabled").and_then(Value::as_bool) == Some(true))
        .collect();

    let requested_exact = requested_account_id.as_deref().and_then(|aid| {
        enabled_accounts
            .iter()
            .find(|acc| acc.get("id").and_then(Value::as_str) == Some(aid))
            .copied()
    });

    let is_manual_home_provider_str = |raw: &str| {
        SupportedProvider::from_id(raw).is_ok_and(SupportedProvider::supports_manual_home_env)
    };

    let matched_manual_provider_for_alias = |aid: &str| {
        SupportedProvider::ALL.into_iter().find(|p| {
            p.supports_manual_home_env() && p.descriptor().setup.matches_legacy_account_alias(aid)
        })
    };

    let active_manual_account = enabled_accounts
        .iter()
        .find(|acc| {
            acc.get("providerKind")
                .and_then(Value::as_str)
                .is_some_and(is_manual_home_provider_str)
        })
        .copied();

    let manual_target_provider =
        if requested_provider_enum.is_some() || requested_provider.is_some() {
            requested_provider_enum.filter(|p| p.supports_manual_home_env())
        } else if let Some(acc) = requested_exact
            && let Some(prov) = acc
                .get("providerKind")
                .and_then(Value::as_str)
                .and_then(|raw| SupportedProvider::from_id(raw).ok())
                .filter(|p| p.supports_manual_home_env())
        {
            Some(prov)
        } else if let Some(prov) = requested_account_id
            .as_deref()
            .and_then(matched_manual_provider_for_alias)
        {
            Some(prov)
        } else if requested_account_id.is_none() {
            active_manual_account
                .and_then(|acc| acc.get("providerKind").and_then(Value::as_str))
                .and_then(|raw| SupportedProvider::from_id(raw).ok())
                .filter(|p| p.supports_manual_home_env())
        } else {
            None
        };

    let matched_account: Option<&Value> = if let Some(target_prov) = manual_target_provider {
        if let Some(acc) = requested_exact
            && acc
                .get("providerKind")
                .and_then(Value::as_str)
                .is_some_and(|raw| SupportedProvider::from_id(raw).ok() == Some(target_prov))
        {
            Some(acc)
        } else if requested_account_id.as_deref().is_some_and(|aid| {
            target_prov
                .descriptor()
                .setup
                .matches_legacy_account_alias(aid)
        }) {
            None
        } else {
            enabled_accounts
                .iter()
                .find(|acc| {
                    acc.get("providerKind")
                        .and_then(Value::as_str)
                        .is_some_and(|raw| {
                            SupportedProvider::from_id(raw).ok() == Some(target_prov)
                        })
                })
                .copied()
        }
    } else if let Some(ref prov) = requested_provider {
        if let Some(acc) = requested_exact
            && acc
                .get("providerKind")
                .and_then(Value::as_str)
                .is_some_and(|pk| normalize_provider_id(pk) == prov.as_str())
        {
            Some(acc)
        } else {
            enabled_accounts
                .iter()
                .find(|acc| {
                    acc.get("providerKind")
                        .and_then(Value::as_str)
                        .is_some_and(|pk| normalize_provider_id(pk) == prov.as_str())
                })
                .copied()
        }
    } else {
        requested_exact
    };

    let mut ready = Map::new();
    ready.insert("type".to_string(), json!("pty.ready"));
    ready.insert("cols".to_string(), json!(cols));
    ready.insert("rows".to_string(), json!(rows));

    let resolved_account_id = matched_account
        .and_then(|acc| acc.get("id").and_then(Value::as_str))
        .map(ToString::to_string)
        .or_else(|| {
            if let Some(target_prov) = manual_target_provider
                && requested_account_id.as_deref().is_some_and(|aid| {
                    target_prov
                        .descriptor()
                        .setup
                        .matches_legacy_account_alias(aid)
                })
            {
                requested_account_id.clone()
            } else {
                None
            }
        });
    if let Some(aid) = resolved_account_id {
        ready.insert("accountId".to_string(), json!(aid));
    }

    if let Some(target_prov) = manual_target_provider {
        let effective_data_dir = data_dir.cloned().unwrap_or_else(std::env::temp_dir);
        let home_dir = resolve_user_home_dir(&effective_data_dir);
        if let Some(resolved) =
            target_prov.resolve_manual_home_env(&effective_data_dir, &home_dir, matched_account)
        {
            ready.insert("env".to_string(), json!(resolved.env));
        }
    }

    Value::Object(ready)
}

#[cfg(test)]
mod tests {
    use af_desk_db::EventRecord;
    use serde_json::json;

    use super::TerminalProgressGate;

    #[test]
    fn terminal_progress_gate_drops_late_progress_only_for_finished_turns_and_messages() {
        let mut gate = TerminalProgressGate::default();
        gate.record_persisted(&[
            EventRecord {
                seq: 10,
                session_id: Some("s1".to_string()),
                event_type: "agent.turn.completed".to_string(),
                payload: json!({ "sessionId": "s1", "turnId": "turn-done" }),
                ts: String::new(),
            },
            EventRecord {
                seq: 11,
                session_id: None,
                event_type: "bot.chat.message".to_string(),
                payload: json!({ "botId": "b1", "messageId": "msg-pass1", "phase": "pass1" }),
                ts: String::new(),
            },
            EventRecord {
                seq: 12,
                session_id: None,
                event_type: "bot.chat.message".to_string(),
                payload: json!({ "botId": "b1", "messageId": "msg-done", "phase": "done" }),
                ts: String::new(),
            },
            EventRecord {
                seq: 13,
                session_id: None,
                event_type: "bot.chat.message".to_string(),
                payload: json!({ "botId": "b1", "messageId": "msg-failed", "phase": "failed" }),
                ts: String::new(),
            },
        ]);

        assert!(gate.should_drop_ephemeral(
            "agent.turn.progress",
            &json!({ "sessionId": "s1", "turnId": "turn-done" })
        ));
        assert!(!gate.should_drop_ephemeral(
            "agent.turn.progress",
            &json!({ "sessionId": "s1", "turnId": "turn-active" })
        ));
        assert!(!gate.should_drop_ephemeral(
            "bot.chat.progress",
            &json!({ "botId": "b1", "messageId": "msg-pass1" })
        ));
        assert!(gate.should_drop_ephemeral(
            "bot.chat.progress",
            &json!({ "botId": "b1", "messageId": "msg-done" })
        ));
        assert!(gate.should_drop_ephemeral(
            "bot.chat.progress",
            &json!({ "botId": "b1", "messageId": "msg-failed" })
        ));

        gate.record_persisted(&[EventRecord {
            seq: 14,
            session_id: None,
            event_type: "room.chain_completed".to_string(),
            payload: json!({ "roomId": "r1", "chainId": "chain-done" }),
            ts: String::new(),
        }]);
        assert!(gate.should_drop_ephemeral(
            "room.progress",
            &json!({ "roomId": "r1", "chainId": "chain-done" })
        ));
        assert!(!gate.should_drop_ephemeral(
            "room.progress",
            &json!({ "roomId": "r1", "chainId": "chain-live" })
        ));
    }

    fn room_event(seq: i64, event_type: &str, payload: serde_json::Value) -> EventRecord {
        EventRecord {
            seq,
            session_id: None,
            event_type: event_type.to_string(),
            payload,
            ts: String::new(),
        }
    }

    fn room_progress(chain_id: &str) -> serde_json::Value {
        json!({ "roomId": "r1", "chainId": chain_id, "botId": "b1", "phase": "running" })
    }

    #[test]
    fn terminal_progress_gate_drops_late_room_progress_after_db_room_completed() {
        let mut gate = TerminalProgressGate::default();
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-b")));

        gate.record_persisted(&[room_event(
            20,
            "room.completed",
            json!({
                "roomId": "r1",
                "chainId": "chain-b",
                "state": "COMPLETED",
                "turnSeq": 4,
                "hopCount": 2,
                "hops": 2
            }),
        )]);

        assert!(gate.should_drop_ephemeral("room.progress", &room_progress("chain-b")));
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-next")));
        assert!(!gate.should_drop_ephemeral(
            "room.progress",
            &json!({ "roomId": "r1", "chainId": null, "botId": "b1" })
        ));
    }

    #[test]
    fn terminal_progress_gate_drops_room_progress_for_db_halt_events() {
        let mut gate = TerminalProgressGate::default();
        gate.record_persisted(&[
            room_event(
                30,
                "room.halted_loop",
                json!({ "roomId": "r1", "chainId": "chain-loop", "reason": "loop" }),
            ),
            room_event(
                31,
                "room.halted_budget",
                json!({ "roomId": "r2", "chainId": "chain-budget", "reason": "budget" }),
            ),
        ]);

        assert!(gate.should_drop_ephemeral("room.progress", &room_progress("chain-loop")));
        assert!(gate.should_drop_ephemeral("room.progress", &room_progress("chain-budget")));
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-live")));
    }

    #[test]
    fn terminal_progress_gate_uses_terminal_room_updated_state_for_halt_without_chain_id() {
        let mut gate = TerminalProgressGate::default();
        gate.record_persisted(&[
            room_event(
                40,
                "room.halted",
                json!({ "roomId": "r1", "state": "ESTOPPED", "reason": "owner" }),
            ),
            room_event(
                41,
                "room.updated",
                json!({ "roomId": "r1", "state": "ESTOPPED", "activeChainId": "chain-stopped" }),
            ),
        ]);
        assert!(gate.should_drop_ephemeral("room.progress", &room_progress("chain-stopped")));

        gate.record_persisted(&[
            room_event(
                42,
                "room.updated",
                json!({ "roomId": "r2", "state": "RUNNING", "activeChainId": "chain-running" }),
            ),
            room_event(
                43,
                "room.updated",
                json!({ "roomId": "r3", "state": "AWAITING_OWNER", "activeChainId": "chain-waiting" }),
            ),
            room_event(
                44,
                "room.updated",
                json!({ "roomId": "r4", "state": "IDLE", "activeChainId": "chain-idle" }),
            ),
        ]);
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-running")));
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-waiting")));
        assert!(!gate.should_drop_ephemeral("room.progress", &room_progress("chain-idle")));
    }

    #[test]
    fn terminal_progress_gate_falls_back_to_active_chain_id_when_chain_id_is_null() {
        let mut gate = TerminalProgressGate::default();
        gate.record_persisted(&[room_event(
            50,
            "room.completed",
            json!({ "roomId": "r1", "chainId": null, "activeChainId": "chain-active" }),
        )]);
        assert!(gate.should_drop_ephemeral("room.progress", &room_progress("chain-active")));
        assert!(gate.should_drop_ephemeral(
            "room.progress",
            &json!({ "roomId": "r1", "chainId": null, "activeChainId": "chain-active" })
        ));
        assert!(!gate.should_drop_ephemeral(
            "room.progress",
            &json!({ "roomId": "r1", "chainId": "", "activeChainId": "" })
        ));
    }
}
