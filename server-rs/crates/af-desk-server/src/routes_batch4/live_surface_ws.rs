use std::sync::Arc;

use af_desk_db::DeskDb;
use af_protocol::live_surface::{
    ErrorEvent, LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_INVALID_INPUT,
    LIVE_SURFACE_ERROR_TICKET_INVALID, LIVE_SURFACE_ERROR_VIEWER_LIMIT, LiveSurfaceClientMessage,
    LiveSurfaceEndedEvent, LiveSurfaceServerMessage, LiveSurfaceViewerMode,
};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use tokio::sync::broadcast::error::RecvError;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::approved_recall::RecallProjectScope;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::live_surface_sessions::{
    LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE, LiveSurfaceBroadcast, LiveSurfaceSessionManager,
    LiveSurfaceSlot, LiveSurfaceViewer, VerifiedLiveSurfaceTicket,
};
use crate::mobile_project_scope::session_in_scope;

struct ViewerGuard {
    manager: Arc<LiveSurfaceSessionManager>,
    slot: Arc<LiveSurfaceSlot>,
    viewer_id: String,
    armed: bool,
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        if self.armed
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let manager = Arc::clone(&self.manager);
            let slot = Arc::clone(&self.slot);
            let viewer_id = std::mem::take(&mut self.viewer_id);
            handle.spawn(async move {
                manager.unregister_viewer(&slot, &viewer_id).await;
            });
        }
    }
}

pub async fn serve_live_surface_ws(
    upgraded: Upgraded,
    db: Arc<DeskDb>,
    manager: Arc<LiveSurfaceSessionManager>,
    ticket: VerifiedLiveSurfaceTicket,
    project_scope: RecallProjectScope,
) {
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    let Some(slot) = manager.get_slot(&ticket.surface_id).await else {
        let _ = send_server_msg(
            &mut ws,
            &LiveSurfaceServerMessage::Error(ErrorEvent {
                code: LIVE_SURFACE_ERROR_TICKET_INVALID.to_owned(),
                message: "Live surface not found.".to_owned(),
                retryable: Some(false),
                control_epoch: None,
                input_id: None,
            }),
        )
        .await;
        let _ = ws.close(None).await;
        return;
    };

    if project_scope.is_restricted() {
        let sid_check = slot.session_id.clone();
        let scope_check = project_scope.clone();
        let allowed = run_db(&db, move |d| {
            let aliases = Registry::aliases(d)?;
            session_in_scope(d, &aliases, &scope_check, &sid_check)
        })
        .await
        .unwrap_or(false);
        if !allowed {
            let _ = send_server_msg(
                &mut ws,
                &LiveSurfaceServerMessage::Error(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_FORBIDDEN.to_owned(),
                    message: "Live surface is outside allowed project scope.".to_owned(),
                    retryable: Some(false),
                    control_epoch: None,
                    input_id: None,
                }),
            )
            .await;
            let _ = ws.close(None).await;
            return;
        }
    }

    let mobile_lease_key = ticket.mobile_session_id.clone().or_else(|| {
        ticket
            .actor
            .starts_with("mobile:")
            .then(|| ticket.actor.clone())
    });

    let mut viewer = match manager
        .register_viewer(
            &slot,
            &ticket.actor,
            ticket.can_control,
            slot.viewer_mode,
            Some(slot.default_max_fps),
            mobile_lease_key.clone(),
        )
        .await
    {
        Ok(v) => v,
        Err(err) => {
            let _ = send_server_msg(
                &mut ws,
                &LiveSurfaceServerMessage::Error(ErrorEvent {
                    code: err.code.to_owned(),
                    message: err.message,
                    retryable: Some(false),
                    control_epoch: None,
                    input_id: None,
                }),
            )
            .await;
            let _ = ws.close(None).await;
            return;
        }
    };

    let mut rx = slot.subscribe();
    let mut guard = ViewerGuard {
        manager: Arc::clone(&manager),
        slot: Arc::clone(&slot),
        viewer_id: viewer.viewer_id.clone(),
        armed: true,
    };

    let ready = slot.ready_event(viewer.can_control).await;
    if send_server_msg(&mut ws, &LiveSurfaceServerMessage::Ready(ready))
        .await
        .is_err()
    {
        guard.armed = false;
        manager.unregister_viewer(&slot, &viewer.viewer_id).await;
        return;
    }

    let input_sink = manager.input_sink().await;

    loop {
        tokio::select! {
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let msg = match serde_json::from_str::<LiveSurfaceClientMessage>(&txt) {
                            Ok(parsed) => parsed,
                            Err(err) => {
                                let epoch = slot.current_control_epoch().await;
                                if send_error(
                                    &mut ws,
                                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                                    &format!("Invalid message: {err}"),
                                    Some(epoch),
                                    None,
                                ).await.is_err() {
                                    break;
                                }
                                continue;
                            }
                        };
                        if handle_client_message(
                            &mut ws,
                            &manager,
                            &slot,
                            &mut viewer,
                            msg,
                            mobile_lease_key.as_deref(),
                            input_sink.as_ref(),
                        ).await {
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
                    Ok(LiveSurfaceBroadcast::Event(mut event)) => {
                        if let LiveSurfaceServerMessage::ControlChanged(ref mut ctrl) = event
                            && !viewer.can_control
                        {
                            ctrl.can_control = false;
                        }
                        if send_server_msg(&mut ws, &event).await.is_err() {
                            break;
                        }
                    }
                    Ok(LiveSurfaceBroadcast::Frame { header, payload }) => {
                        if let Some(bytes) = viewer.on_frame(header, payload)
                            && ws.send(Message::Binary(bytes.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Ok(LiveSurfaceBroadcast::ViewerReplaced { viewer_id, reason, .. }) => {
                        if viewer_id == viewer.viewer_id {
                            let epoch = slot.current_control_epoch().await;
                            let _ = send_error(
                                &mut ws,
                                LIVE_SURFACE_ERROR_VIEWER_LIMIT,
                                &reason,
                                Some(epoch),
                                None,
                            ).await;
                            let _ = ws.close(None).await;
                            break;
                        }
                    }
                    Ok(LiveSurfaceBroadcast::Shutdown { surface_id, generation, reason_code, message }) => {
                        let _ = send_server_msg(
                            &mut ws,
                            &LiveSurfaceServerMessage::Ended(LiveSurfaceEndedEvent {
                                surface_id,
                                generation,
                                reason_code: Some(reason_code),
                                message: Some(message),
                            }),
                        ).await;
                        let _ = ws.close(None).await;
                        break;
                    }
                    Err(RecvError::Lagged(_)) => {
                        viewer.reset_generation(slot.current_generation().await);
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    }

    guard.armed = false;
    manager.unregister_viewer(&slot, &viewer.viewer_id).await;
}

async fn handle_client_message(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    manager: &Arc<LiveSurfaceSessionManager>,
    slot: &Arc<LiveSurfaceSlot>,
    viewer: &mut LiveSurfaceViewer,
    msg: LiveSurfaceClientMessage,
    mobile_lease_key: Option<&str>,
    input_sink: Option<&Arc<dyn crate::live_surface_sessions::LiveSurfaceInputSink>>,
) -> bool {
    match msg {
        LiveSurfaceClientMessage::Hello(hello) => {
            if let Err(err) = hello.validate() {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    &err,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            if hello.surface_id != slot.surface_id {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "surfaceId does not match ticket.",
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            if let Some(fps) = hello.max_fps {
                viewer.max_fps = fps;
            }
            let lease_key = if hello.viewer_mode == LiveSurfaceViewerMode::MobileSingle {
                mobile_lease_key
                    .map(ToString::to_string)
                    .or_else(|| Some(viewer.actor.clone()))
            } else {
                None
            };
            manager
                .update_viewer_mode(slot, viewer, hello.viewer_mode, lease_key)
                .await;
            false
        }
        LiveSurfaceClientMessage::Watch(watch) => {
            if let Err(err) = watch.validate() {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    &err,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            if watch.surface_id != slot.surface_id {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "surfaceId does not match ticket.",
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            manager.set_viewer_paused(slot, viewer, false, None).await;
            false
        }
        LiveSurfaceClientMessage::Configure(cfg) => {
            if let Err(err) = cfg.validate() {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    &err,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            if let Some(fps) = cfg.max_fps {
                viewer.max_fps = fps;
            }
            if let Some(quality) = cfg.quality {
                viewer.quality = quality;
            }
            if let Some(scale) = cfg.scale {
                viewer.scale = scale;
            }
            false
        }
        LiveSurfaceClientMessage::Pause(pause) => {
            if let Err(err) = pause.validate() {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    &err,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            manager
                .set_viewer_paused(slot, viewer, true, pause.reason)
                .await;
            false
        }
        LiveSurfaceClientMessage::Resume(_) => {
            manager.set_viewer_paused(slot, viewer, false, None).await;
            false
        }
        LiveSurfaceClientMessage::FrameAck(ack) => {
            if let Some(bytes) = viewer.on_ack(&ack) {
                return ws.send(Message::Binary(bytes.into())).await.is_err();
            }
            false
        }
        LiveSurfaceClientMessage::ControlAcquire(req) => {
            if !viewer.can_control {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_FORBIDDEN,
                    LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            if let Err(err) = req.validate() {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    &err,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            match slot
                .claim_control(&viewer.viewer_id, viewer.can_control, &req)
                .await
            {
                Ok(_) => false,
                Err(err_event) => send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err(),
            }
        }
        LiveSurfaceClientMessage::ControlRelease(req) => {
            if !viewer.can_control {
                let epoch = slot.current_control_epoch().await;
                return send_error(
                    ws,
                    LIVE_SURFACE_ERROR_FORBIDDEN,
                    LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE,
                    Some(epoch),
                    None,
                )
                .await
                .is_err();
            }
            match slot
                .release_control(&viewer.viewer_id, viewer.can_control, &req)
                .await
            {
                Ok(_) => false,
                Err(err_event) => send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err(),
            }
        }
        LiveSurfaceClientMessage::ControlInput(input) => {
            match slot
                .dispatch_input(&viewer.viewer_id, viewer.can_control, &input, input_sink)
                .await
            {
                Ok(ack) => send_server_msg(ws, &LiveSurfaceServerMessage::InputAck(ack))
                    .await
                    .is_err(),
                Err(err_event) => send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err(),
            }
        }
        LiveSurfaceClientMessage::Close(_) => {
            let _ = ws.close(None).await;
            true
        }
    }
}

async fn send_error(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: &str,
    message: &str,
    control_epoch: Option<u64>,
    input_id: Option<String>,
) -> Result<(), ()> {
    send_server_msg(
        ws,
        &LiveSurfaceServerMessage::Error(ErrorEvent {
            code: code.to_owned(),
            message: message.to_owned(),
            retryable: Some(false),
            control_epoch,
            input_id,
        }),
    )
    .await
}

async fn send_server_msg(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    msg: &LiveSurfaceServerMessage,
) -> Result<(), ()> {
    let Ok(payload) = serde_json::to_string(msg) else {
        return Err(());
    };
    ws.send(Message::Text(payload.into())).await.map_err(|_| ())
}
