use std::sync::Arc;

use af_desk_db::DeskDb;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

use crate::http_primitives::{parse_query_map, run_db};

use super::cdp::ScreencastFrame;
use super::{LiveBrowserManager, WorkbenchBroadcast, WorkbenchSessionSlot, is_safe_browser_id};

const DEFAULT_QUALITY: u32 = 75;
const DEFAULT_MAX_WIDTH: u32 = 1280;
const DEFAULT_MAX_HEIGHT: u32 = 800;
const DEFAULT_MAX_FPS: u32 = 15;

#[derive(Clone, Copy)]
struct ViewerSettings {
    quality: u32,
    max_width: u32,
    max_height: u32,
    max_fps: u32,
}

struct ViewerLoopState {
    owner: bool,
    round: super::cdp::decision::Round,
    previous: Option<super::cdp::boxing::Move>,
    observation: Option<super::cdp::decision::Observation>,
    session_id: String,
    viewer_id: String,
    wants_watch: bool,
    watching: bool,
    settings: ViewerSettings,
}

struct ViewerRegistrationGuard {
    slot: Arc<WorkbenchSessionSlot>,
    viewer_id: String,
    armed: bool,
}

impl Drop for ViewerRegistrationGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let slot = Arc::clone(&self.slot);
            let viewer_id = std::mem::take(&mut self.viewer_id);
            handle.spawn(async move {
                slot.unregister_viewer(&viewer_id).await;
            });
        }
    }
}

pub async fn serve_workbench_browser_ws(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    owner: bool,
    project_scope: crate::approved_recall::RecallProjectScope,
    db: Arc<DeskDb>,
    manager: Option<Arc<LiveBrowserManager>>,
    session_locker: super::SessionLocker,
    raw_query: Option<String>,
) {
    let Some(manager) = manager else {
        let _ = send_error(
            ws,
            "browser_unavailable",
            "Live browser manager unavailable",
        )
        .await;
        let _ = ws.close(None).await;
        return;
    };
    let query = parse_query_map(raw_query.as_deref());
    let Some(session_id) = query
        .get("sessionId")
        .map(|s| s.trim())
        .filter(|s| is_safe_browser_id(s))
        .map(ToString::to_string)
    else {
        let _ = send_error(ws, "invalid_session_id", "Missing or invalid sessionId").await;
        let _ = ws.close(None).await;
        return;
    };
    let sid_check = session_id.clone();
    let scope_check = project_scope.clone();
    let allowed = run_db(&db, move |d| {
        d.get_session(&sid_check)?;
        let aliases = crate::features::read_api::registry::Registry::aliases(d)?;
        crate::mobile_project_scope::session_in_scope(d, &aliases, &scope_check, &sid_check)
    })
    .await
    .unwrap_or(false);
    if !allowed {
        let _ = send_error(ws, "session_not_found", "Session not found").await;
        let _ = ws.close(None).await;
        return;
    }

    let open_on_connect = query.get("open").map(String::as_str) == Some("1");
    let native = query.get("native").map(String::as_str) == Some("1");
    let mut viewer = ViewerLoopState {
        owner,
        round: Default::default(),
        previous: None,
        observation: None,
        session_id: session_id.clone(),
        viewer_id: format!("ui-{}", Uuid::new_v4()),
        wants_watch: !native,
        watching: false,
        settings: ViewerSettings {
            quality: parse_bounded_u32(query.get("quality"), 10, 100, DEFAULT_QUALITY),
            max_width: parse_bounded_u32(query.get("maxWidth"), 100, 7680, DEFAULT_MAX_WIDTH),
            max_height: parse_bounded_u32(query.get("maxHeight"), 100, 4320, DEFAULT_MAX_HEIGHT),
            max_fps: parse_bounded_u32(query.get("maxFps"), 1, 60, DEFAULT_MAX_FPS),
        },
    };
    let slot = manager.workbench_slot(&viewer.session_id).await;
    slot.register_viewer(&viewer.viewer_id).await;
    let mut viewer_guard = ViewerRegistrationGuard {
        slot: Arc::clone(&slot),
        viewer_id: viewer.viewer_id.clone(),
        armed: true,
    };
    let mut rx = slot.subscribe();

    let open_ctx = BrowserOpenContext {
        db: &db,
        project_scope: &project_scope,
        session_locker: &session_locker,
    };
    if open_on_connect
        && let Err((code, message)) =
            open_workbench_locked(&open_ctx, &manager, &slot, &viewer.session_id, None, true).await
    {
        let _ = send_error(ws, code, &message).await;
    }

    if send_initial_snapshot(ws, &slot, &mut viewer).await.is_err() {
        viewer_guard.armed = false;
        slot.unregister_viewer(&viewer.viewer_id).await;
        return;
    }

    loop {
        tokio::select! {
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let Ok(msg) = serde_json::from_str::<Value>(&txt) else {
                            if send_error(ws, "bad_message", "Invalid JSON message").await.is_err() {
                                break;
                            }
                            continue;
                        };
                        let open_ctx = BrowserOpenContext { db: &db, project_scope: &project_scope, session_locker: &session_locker };
                        if handle_client_message(ws, &open_ctx, &manager, &slot, &mut viewer, &msg).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if ws.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            ev = rx.recv() => {
                match ev {
                    Ok(broadcast_ev) => {
                        if handle_broadcast(ws, &slot, &mut viewer, broadcast_ev).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if !drain_lagged_broadcast(&mut rx) {
                            break;
                        }
                        if send_snapshot(ws, &slot, &mut viewer, false).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    }

    viewer_guard.armed = false;
    slot.unregister_viewer(&viewer.viewer_id).await;
}

async fn send_initial_snapshot<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    slot: &WorkbenchSessionSlot,
    viewer: &mut ViewerLoopState,
) -> Result<(), ()> {
    send_snapshot(ws, slot, viewer, true).await
}

fn drain_lagged_broadcast(rx: &mut tokio::sync::broadcast::Receiver<WorkbenchBroadcast>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(_) | Err(TryRecvError::Lagged(_)) => continue,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Closed) => return false,
        }
    }
}

fn should_restart_screencast(
    wants_watch: bool,
    sync_watch: bool,
    watching: bool,
    screencast_active: bool,
) -> bool {
    wants_watch && (sync_watch || !watching || !screencast_active)
}

async fn send_snapshot<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    slot: &WorkbenchSessionSlot,
    viewer: &mut ViewerLoopState,
    sync_watch: bool,
) -> Result<(), ()> {
    if let Some(cdp) = slot.active_cdp().await {
        let tabs = cdp.list_tabs().await;
        let dialogs = cdp.list_dialogs().await;
        let vp = cdp.current_viewport().await;
        let owner = slot.current_owner().await;
        let screencast_active = if sync_watch || !viewer.watching {
            false
        } else {
            cdp.is_screencast_active().await
        };
        let should_watch = should_restart_screencast(
            viewer.wants_watch,
            sync_watch,
            viewer.watching,
            screencast_active,
        );
        let initial_frame = if should_watch {
            viewer.watching = true;
            slot.set_watching(
                &viewer.viewer_id,
                true,
                viewer.settings.quality,
                viewer.settings.max_width,
                viewer.settings.max_height,
                viewer.settings.max_fps,
            )
            .await
            .ok()
            .flatten()
        } else if viewer.wants_watch && viewer.watching {
            if tabs.is_empty() {
                slot.clear_latest_frame().await;
                None
            } else {
                slot.recovery_frame(&cdp).await
            }
        } else {
            None
        };
        send_json(
            ws,
            &json!({
                "type": "state",
                "viewerId": viewer.viewer_id,
                "open": true,
                "watching": viewer.watching,
                "tabs": tabs,
                "engine": "runner",
            }),
        )
        .await?;
        send_json(
            ws,
            &json!({
                "type": "dialogs",
                "dialogs": dialogs,
            }),
        )
        .await?;
        send_json(
            ws,
            &json!({
                "type": "viewport",
                "width": vp.width,
                "height": vp.height,
                "deviceScaleFactor": vp.device_scale_factor,
                "mine": owner.as_deref() == Some(viewer.viewer_id.as_str()),
            }),
        )
        .await?;
        if let Some(frame) = initial_frame {
            send_frame(ws, &frame).await?;
        }
    } else {
        viewer.watching = false;
        send_json(
            ws,
            &json!({
                "type": "state",
                "viewerId": viewer.viewer_id,
                "open": false,
                "watching": false,
                "tabs": [],
            }),
        )
        .await?;
    }
    Ok(())
}

struct BrowserOpenContext<'a> {
    db: &'a Arc<DeskDb>,
    project_scope: &'a crate::approved_recall::RecallProjectScope,
    session_locker: &'a super::SessionLocker,
}

async fn open_workbench_locked(
    open_ctx: &BrowserOpenContext<'_>,
    manager: &LiveBrowserManager,
    slot: &WorkbenchSessionSlot,
    session_id: &str,
    url: Option<&str>,
    only_if_closed: bool,
) -> Result<(), (&'static str, String)> {
    let lock = (open_ctx.session_locker)(session_id);
    let _guard = lock.lock().await;
    if only_if_closed && slot.active_cdp().await.is_some() {
        return Ok(());
    }
    if let Err((code, message)) =
        super::session_allows_browser_open(open_ctx.db, session_id, open_ctx.project_scope).await
    {
        return Err((code, message.to_string()));
    }
    manager
        .open_workbench_session(session_id, url)
        .await
        .map(|_| ())
        .map_err(|err| (err.code, err.message))
}

async fn handle_client_message<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    open_ctx: &BrowserOpenContext<'_>,
    manager: &LiveBrowserManager,
    slot: &WorkbenchSessionSlot,
    viewer: &mut ViewerLoopState,
    msg: &Value,
) -> Result<(), ()> {
    let Some(msg_type) = msg.get("type").and_then(Value::as_str) else {
        return send_error(ws, "bad_message", "Missing message type").await;
    };
    let pending = viewer.observation.take();
    match msg_type {
        "decision.observe" | "decision.apply" => {
            let Some(cdp) = slot.active_cdp().await else {
                return send_error(ws, "browser_not_open", "Session browser is not open").await;
            };
            let result = if msg_type == "decision.observe" {
                let mode = msg.get("game").map(|v| v.as_str().unwrap_or(""));
                if mode.is_some() && !viewer.owner {
                    return send_error(ws, "owner_required", "Owner required").await;
                }
                cdp.observe_decision(mode, viewer.previous, &mut viewer.round)
                    .await
                    .map(|(ticket, payload)| {
                        if mode != Some("prepare") {
                            viewer.observation = Some(ticket);
                        }
                        payload
                    })
            } else {
                cdp.apply_decision(pending, msg).await.inspect(|result| {
                    viewer.previous = serde_json::from_value(result["choice"].clone()).ok();
                    viewer.round.confirm(result);
                })
            };
            match result {
                Ok(payload) => send_json(ws, &payload).await,
                Err(err) => send_error(ws, err.code, &err.message).await,
            }
        }
        "open" => {
            let url = msg
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match open_workbench_locked(open_ctx, manager, slot, &viewer.session_id, url, false)
                .await
            {
                Ok(()) => send_initial_snapshot(ws, slot, viewer).await,
                Err((code, message)) => send_error(ws, code, &message).await,
            }
        }
        "watch" => {
            viewer.wants_watch = true;
            if let Some(s) = msg.get("settings") {
                viewer.settings.quality =
                    parse_json_u32(s.get("quality"), 10, 100, viewer.settings.quality);
                viewer.settings.max_width =
                    parse_json_u32(s.get("maxWidth"), 100, 7680, viewer.settings.max_width);
                viewer.settings.max_height =
                    parse_json_u32(s.get("maxHeight"), 100, 4320, viewer.settings.max_height);
                viewer.settings.max_fps =
                    parse_json_u32(s.get("maxFps"), 1, 60, viewer.settings.max_fps);
            }
            if slot.active_cdp().await.is_some() {
                viewer.watching = true;
                if let Ok(Some(frame)) = slot
                    .set_watching(
                        &viewer.viewer_id,
                        true,
                        viewer.settings.quality,
                        viewer.settings.max_width,
                        viewer.settings.max_height,
                        viewer.settings.max_fps,
                    )
                    .await
                {
                    send_frame(ws, &frame).await?;
                }
            }
            Ok(())
        }
        "unwatch" => {
            viewer.wants_watch = false;
            viewer.watching = false;
            let _ = slot
                .set_watching(
                    &viewer.viewer_id,
                    false,
                    viewer.settings.quality,
                    viewer.settings.max_width,
                    viewer.settings.max_height,
                    viewer.settings.max_fps,
                )
                .await;
            Ok(())
        }
        "viewport" => {
            let Some(width) = msg
                .get("width")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&w| (1..=16_384).contains(&w))
            else {
                return send_error(ws, "bad_message", "Invalid viewport width").await;
            };
            let Some(height) = msg
                .get("height")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&h| (1..=16_384).contains(&h))
            else {
                return send_error(ws, "bad_message", "Invalid viewport height").await;
            };
            let dpr = msg
                .get("deviceScaleFactor")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && (0.25..=8.0).contains(v))
                .unwrap_or(1.0);
            let claim = msg.get("claim").and_then(Value::as_bool).unwrap_or(false);
            if let Err(err) = slot
                .report_viewport(&viewer.viewer_id, width, height, dpr, claim)
                .await
            {
                return send_error(ws, err.code, &err.message).await;
            }
            Ok(())
        }
        "input" => {
            let Some(input) = msg.get("input") else {
                return send_error(ws, "bad_message", "Missing input payload").await;
            };
            let Some(cdp) = slot.active_cdp().await else {
                return send_error(ws, "browser_not_open", "Session browser is not open").await;
            };
            if let Err(err) = cdp.dispatch_input(input).await {
                return send_error(ws, err.code, &err.message).await;
            }
            Ok(())
        }
        "dialog" => {
            let Some(dialog_id) = msg.get("dialogId").and_then(Value::as_str) else {
                return send_error(ws, "bad_message", "Missing dialogId").await;
            };
            let Some(accept) = msg.get("accept").and_then(Value::as_bool) else {
                return send_error(ws, "bad_message", "Missing accept flag").await;
            };
            let prompt_text = msg.get("promptText").and_then(Value::as_str);
            if let Some(cdp) = slot.active_cdp().await
                && let Err(err) = cdp.handle_dialog(dialog_id, accept, prompt_text).await
            {
                return send_error(ws, err.code, &err.message).await;
            }
            Ok(())
        }
        _ => send_error(ws, "bad_message", "Unsupported message type").await,
    }
}

async fn handle_broadcast(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    slot: &WorkbenchSessionSlot,
    viewer: &mut ViewerLoopState,
    ev: WorkbenchBroadcast,
) -> Result<(), ()> {
    match ev {
        WorkbenchBroadcast::State { open, tabs } => {
            if !open {
                viewer.watching = false;
                return send_json(
                    ws,
                    &json!({
                        "type": "state",
                        "viewerId": viewer.viewer_id,
                        "open": false,
                        "watching": false,
                        "tabs": [],
                    }),
                )
                .await;
            }
            let frame = if viewer.wants_watch {
                viewer.watching = true;
                slot.set_watching(
                    &viewer.viewer_id,
                    true,
                    viewer.settings.quality,
                    viewer.settings.max_width,
                    viewer.settings.max_height,
                    viewer.settings.max_fps,
                )
                .await
                .ok()
                .flatten()
            } else {
                None
            };
            send_json(
                ws,
                &json!({
                    "type": "state",
                    "viewerId": viewer.viewer_id,
                    "open": true,
                    "watching": viewer.watching,
                    "tabs": tabs,
                    "engine": "runner",
                }),
            )
            .await?;
            if let Some(frame) = frame {
                send_frame(ws, &frame).await?;
            }
            Ok(())
        }
        WorkbenchBroadcast::Tabs(tabs) => {
            if tabs.is_empty() {
                viewer.watching = false;
                send_json(ws, &json!({ "type": "tabs", "tabs": [] })).await
            } else {
                send_json(
                    ws,
                    &json!({ "type": "tabs", "tabs": tabs, "engine": "runner" }),
                )
                .await
            }
        }
        WorkbenchBroadcast::Dialogs { dialogs, closed } => {
            let mut msg = json!({
                "type": "dialogs",
                "dialogs": dialogs,
            });
            if let Some(closed_val) = closed {
                msg["closed"] = closed_val;
            }
            send_json(ws, &msg).await
        }
        WorkbenchBroadcast::Viewport { viewport, owner_id } => {
            send_json(
                ws,
                &json!({
                    "type": "viewport",
                    "width": viewport.width,
                    "height": viewport.height,
                    "deviceScaleFactor": viewport.device_scale_factor,
                    "mine": owner_id.as_deref() == Some(viewer.viewer_id.as_str()),
                }),
            )
            .await
        }
        WorkbenchBroadcast::Frame(frame) => {
            if viewer.watching {
                send_frame(ws, &frame).await
            } else {
                Ok(())
            }
        }
    }
}

async fn send_frame<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    frame: &ScreencastFrame,
) -> Result<(), ()> {
    let mut payload = json!({
        "type": "frame",
        "mediaType": frame.media_type,
        "data": frame.data,
        "width": frame.width,
        "height": frame.height,
        "metadata": frame.metadata,
    });
    if let Some(tab_id) = &frame.tab_id {
        payload["tabId"] = json!(tab_id);
    }
    send_json(ws, &payload).await
}

async fn send_error<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    code: &str,
    message: &str,
) -> Result<(), ()> {
    send_json(
        ws,
        &json!({
            "type": "error",
            "code": code,
            "message": message,
        }),
    )
    .await
}

async fn send_json<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    value: &Value,
) -> Result<(), ()> {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .map_err(|_| ())
}

fn parse_bounded_u32(raw: Option<&String>, min: u32, max: u32, default: u32) -> u32 {
    raw.and_then(|s| s.parse::<u32>().ok())
        .map(|v| v.clamp(min, max))
        .unwrap_or(default)
}

fn parse_json_u32(raw: Option<&Value>, min: u32, max: u32, default: u32) -> u32 {
    raw.and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .map(|v| v.clamp(min, max))
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::browser_live::cdp::FrameMetadataDto;
    use tokio_tungstenite::tungstenite::protocol::Role;

    fn sample_frame(data: &str, tab_id: &str) -> ScreencastFrame {
        ScreencastFrame {
            media_type: "image/jpeg".to_string(),
            data: data.to_string(),
            width: 1280,
            height: 720,
            tab_id: Some(tab_id.to_string()),
            metadata: FrameMetadataDto {
                timestamp: Some(1.0),
                device_width: 1280.0,
                device_height: 720.0,
                page_scale_factor: 1.0,
                offset_top: 0.0,
                scroll_offset_x: 0.0,
                scroll_offset_y: 0.0,
            },
        }
    }

    #[tokio::test]
    async fn lagged_viewer_recovers_latest_frame_without_restarting_active_stream() {
        assert!(!should_restart_screencast(true, false, true, true));
        assert!(should_restart_screencast(true, false, true, false));
        assert!(should_restart_screencast(true, true, true, true));
        assert!(!should_restart_screencast(false, true, false, false));

        let slot = WorkbenchSessionSlot::new();
        let mut rx = slot.subscribe();
        for idx in 1..=70 {
            slot.publish_frame(sample_frame(&format!("frame-{idx}"), "tab-1"))
                .await;
        }
        assert!(matches!(rx.recv().await, Err(RecvError::Lagged(_))));
        assert!(drain_lagged_broadcast(&mut rx));
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        let (server_io, client_io) = tokio::io::duplex(64 * 1024);
        let mut server_ws = WebSocketStream::from_raw_socket(server_io, Role::Server, None).await;
        let mut client_ws = WebSocketStream::from_raw_socket(client_io, Role::Client, None).await;

        let recovered = slot.latest_frame().await.expect("cached latest frame");
        send_frame(&mut server_ws, &recovered)
            .await
            .expect("send recovered frame");

        let msg = client_ws.next().await.expect("ws msg").expect("ws ok");
        let text = msg.into_text().expect("text frame");
        let payload: Value = serde_json::from_str(&text).expect("json frame");
        assert_eq!(payload["type"], "frame");
        assert_eq!(payload["data"], "frame-70");
        assert_eq!(payload["tabId"], "tab-1");

        slot.publish_frame(sample_frame("frame-71", "tab-1")).await;
        match rx.recv().await.expect("next broadcast after recovery") {
            WorkbenchBroadcast::Frame(next_frame) => {
                assert_eq!(next_frame.data, "frame-71");
                assert_eq!(next_frame.tab_id.as_deref(), Some("tab-1"));
            }
            other => panic!("expected frame-71, got {other:?}"),
        }
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));

        slot.clear_latest_frame().await;
        assert!(slot.latest_frame().await.is_none());
    }

    struct NotifyPendingWriteStream {
        inner: tokio::io::DuplexStream,
        write_pending: Arc<tokio::sync::Notify>,
    }

    impl tokio::io::AsyncRead for NotifyPendingWriteStream {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
        }
    }

    impl tokio::io::AsyncWrite for NotifyPendingWriteStream {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            let res = std::pin::Pin::new(&mut self.inner).poll_write(cx, buf);
            if matches!(res, std::task::Poll::Pending) {
                self.write_pending.notify_one();
            }
            res
        }

        fn poll_flush(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.inner).poll_flush(cx)
        }

        fn poll_shutdown(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
        }
    }

    #[tokio::test]
    async fn open_workbench_releases_session_lock_before_ws_send() {
        let root = std::env::temp_dir().join(format!("af-wb-ws-lock-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("temp dir");
        let db = Arc::new(DeskDb::open(&root.join("desk.db"), None).expect("open db"));
        let (_shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        let manager = LiveBrowserManager::start(&root, shutdown_rx).expect("browser manager");
        let session_lock = Arc::new(tokio::sync::Mutex::new(()));
        let locker_ref = Arc::clone(&session_lock);
        let session_locker: crate::features::browser_live::SessionLocker =
            Arc::new(move |_| Arc::clone(&locker_ref));
        let project_scope = crate::approved_recall::RecallProjectScope::Unrestricted;
        let open_ctx = BrowserOpenContext {
            db: &db,
            project_scope: &project_scope,
            session_locker: &session_locker,
        };
        let slot = WorkbenchSessionSlot::new();
        let mut viewer = ViewerLoopState {
            owner: true,
            round: Default::default(),
            previous: None,
            observation: None,
            session_id: "missing-session".to_string(),
            viewer_id: format!("ui-{}", Uuid::new_v4()),
            wants_watch: false,
            watching: false,
            settings: ViewerSettings {
                quality: DEFAULT_QUALITY,
                max_width: DEFAULT_MAX_WIDTH,
                max_height: DEFAULT_MAX_HEIGHT,
                max_fps: DEFAULT_MAX_FPS,
            },
        };

        let (server_io, _client_io) = tokio::io::duplex(1);
        let write_pending = Arc::new(tokio::sync::Notify::new());
        let server_io = NotifyPendingWriteStream {
            inner: server_io,
            write_pending: Arc::clone(&write_pending),
        };
        let mut server_ws = WebSocketStream::from_raw_socket(server_io, Role::Server, None).await;
        let open_msg = json!({ "type": "open" });
        {
            let msg_fut = handle_client_message(
                &mut server_ws,
                &open_ctx,
                &manager,
                &slot,
                &mut viewer,
                &open_msg,
            );
            tokio::pin!(msg_fut);
            tokio::select! {
                res = &mut msg_fut => {
                    panic!("expected handle_client_message WS send to block on backpressure, got {res:?}");
                }
                res = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    write_pending.notified(),
                ) => {
                    res.expect("timed out waiting for AsyncWrite::poll_write to return Pending");
                }
            }
            assert!(
                session_lock.try_lock().is_ok(),
                "session lock must be free while handle_client_message waits on stalled WS send"
            );
        }

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
