use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_protocol::live_surface::{
    ErrorEvent, LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_INVALID_INPUT,
    LIVE_SURFACE_ERROR_TICKET_INVALID, LIVE_SURFACE_ERROR_VIEWER_LIMIT, LiveSurfaceClientMessage,
    LiveSurfaceEndedEvent, LiveSurfaceServerMessage, LiveSurfaceState, LiveSurfaceViewerMode,
};
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use tokio::sync::broadcast::error::RecvError;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::approved_recall::RecallProjectScope;
use crate::auth::{SessionEndReason, SessionSubscription};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::live_surface_sessions::{
    LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE, LiveSurfaceBroadcast, LiveSurfaceSessionManager,
    LiveSurfaceSlot, LiveSurfaceViewer, ResyncSnapshot, VerifiedLiveSurfaceTicket,
    is_server_forced_pause,
};
use crate::mobile_project_scope::session_in_scope;

pub type AllowedProjectsResolver = Arc<dyn Fn(&str) -> Option<RecallProjectScope> + Send + Sync>;

pub struct LiveSurfaceWsContext {
    pub db: Arc<DeskDb>,
    pub manager: Arc<LiveSurfaceSessionManager>,
    pub ticket: VerifiedLiveSurfaceTicket,
    pub project_scope: RecallProjectScope,
    pub session_subscription: Option<SessionSubscription>,
    pub allowed_projects: Option<AllowedProjectsResolver>,
}

struct ViewerGuard {
    manager: Arc<LiveSurfaceSessionManager>,
    slot: Arc<LiveSurfaceSlot>,
    viewer_id: String,
    armed: bool,
}

impl Drop for ViewerGuard {
    fn drop(&mut self) {
        if self.armed {
            self.manager.unregister_viewer(&self.slot, &self.viewer_id);
        }
    }
}

async fn wait_scope_change(sub: &mut Option<SessionSubscription>) -> bool {
    match sub {
        Some(session) => session.wait_scope_changed().await,
        None => std::future::pending().await,
    }
}

async fn wait_revoked(sub: &mut Option<SessionSubscription>) -> SessionEndReason {
    match sub {
        Some(session) => session.wait_revoked().await,
        None => std::future::pending().await,
    }
}

fn session_end_message(reason: SessionEndReason, is_mobile: bool) -> &'static str {
    match (reason, is_mobile) {
        (SessionEndReason::Expired, true) => "Mobile session expired.",
        (SessionEndReason::Expired, false) => "Session expired.",
        (SessionEndReason::Revoked, true) => "Mobile session revoked.",
        (SessionEndReason::Revoked, false) => "Session revoked.",
    }
}

fn session_end_reason_code(reason: SessionEndReason) -> &'static str {
    match reason {
        SessionEndReason::Expired => "session_expired",
        SessionEndReason::Revoked => "session_revoked",
    }
}

async fn close_with_error(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    code: &str,
    message: &str,
    control_epoch: Option<u64>,
) {
    let _ = tokio::time::timeout(Duration::from_millis(250), async {
        let _ = send_error(ws, code, message, control_epoch, None).await;
        let _ = ws.close(None).await;
    })
    .await;
}

async fn session_allows_surface(
    db: &Arc<DeskDb>,
    session_id: &str,
    scope: &RecallProjectScope,
) -> bool {
    if !scope.is_restricted() {
        return true;
    }
    let sid_check = session_id.to_owned();
    let scope_check = scope.clone();
    run_db(db, move |d| {
        let aliases = Registry::aliases(d)?;
        session_in_scope(d, &aliases, &scope_check, &sid_check)
    })
    .await
    .unwrap_or(false)
}

pub async fn serve_live_surface_ws(upgraded: Upgraded, ctx: LiveSurfaceWsContext) {
    let LiveSurfaceWsContext {
        db,
        manager,
        ticket,
        project_scope,
        mut session_subscription,
        allowed_projects,
    } = ctx;
    let mut ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    let Some(slot) = manager.get_slot(&ticket.surface_id) else {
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

    if !session_allows_surface(&db, &slot.session_id, &project_scope).await {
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

    let is_mobile = ticket.actor.starts_with("mobile:");
    if let Some(reason) = session_subscription
        .as_ref()
        .and_then(SessionSubscription::end_reason)
    {
        close_with_error(
            &mut ws,
            "unauthorized",
            session_end_message(reason, is_mobile),
            None,
        )
        .await;
        return;
    }

    let mobile_session_id = if is_mobile {
        let Some(sid) = ticket.mobile_session_id.clone() else {
            let _ = send_server_msg(
                &mut ws,
                &LiveSurfaceServerMessage::Error(ErrorEvent {
                    code: LIVE_SURFACE_ERROR_TICKET_INVALID.to_owned(),
                    message: "Mobile live surface ticket is missing session identity.".to_owned(),
                    retryable: Some(false),
                    control_epoch: None,
                    input_id: None,
                }),
            )
            .await;
            let _ = ws.close(None).await;
            return;
        };
        Some(sid)
    } else {
        ticket.mobile_session_id.clone()
    };
    let initial_mode = if is_mobile {
        LiveSurfaceViewerMode::MobileSingle
    } else {
        slot.viewer_mode
    };

    let mut control_rx = slot.subscribe_control();
    let mut frame_rx = slot.subscribe_frames();
    let mut viewer = match manager.register_viewer(
        &slot,
        &ticket.actor,
        ticket.can_control,
        initial_mode,
        Some(slot.default_max_fps),
        mobile_session_id.clone(),
    ) {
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

    let mut guard = ViewerGuard {
        manager: Arc::clone(&manager),
        slot: Arc::clone(&slot),
        viewer_id: viewer.viewer_id.clone(),
        armed: true,
    };

    if let Some(reason) = session_subscription
        .as_ref()
        .and_then(SessionSubscription::end_reason)
    {
        slot.release_control_if_owner(&viewer.viewer_id, session_end_reason_code(reason));
        let epoch = slot.current_control_epoch();
        close_with_error(
            &mut ws,
            "unauthorized",
            session_end_message(reason, is_mobile),
            Some(epoch),
        )
        .await;
        guard.armed = false;
        manager.unregister_viewer(&slot, &viewer.viewer_id);
        return;
    }

    let ready = slot.ready_event(viewer.can_control);
    if send_server_msg(&mut ws, &LiveSurfaceServerMessage::Ready(ready))
        .await
        .is_err()
    {
        guard.armed = false;
        manager.unregister_viewer(&slot, &viewer.viewer_id);
        return;
    }

    let mut current_scope = project_scope;
    let mut revoke_subscription = session_subscription.clone();
    let input_sink = manager.input_sink();

    loop {
        tokio::select! {
            reason = wait_revoked(&mut revoke_subscription) => {
                slot.release_control_if_owner(&viewer.viewer_id, session_end_reason_code(reason));
                let epoch = slot.current_control_epoch();
                close_with_error(
                    &mut ws,
                    "unauthorized",
                    session_end_message(reason, is_mobile),
                    Some(epoch),
                ).await;
                break;
            }
            changed = wait_scope_change(&mut session_subscription) => {
                if !changed {
                    let reason = session_subscription
                        .as_ref()
                        .and_then(SessionSubscription::end_reason)
                        .unwrap_or(SessionEndReason::Revoked);
                    slot.release_control_if_owner(
                        &viewer.viewer_id,
                        session_end_reason_code(reason),
                    );
                    let epoch = slot.current_control_epoch();
                    close_with_error(
                        &mut ws,
                        "unauthorized",
                        session_end_message(reason, is_mobile),
                        Some(epoch),
                    ).await;
                    break;
                }
                if let Some(sid) = mobile_session_id.as_deref() {
                    let updated_scope = allowed_projects
                        .as_ref()
                        .and_then(|resolve| resolve(sid));
                    let Some(resolved_scope) = updated_scope else {
                        let reason = session_subscription
                            .as_ref()
                            .and_then(SessionSubscription::end_reason)
                            .unwrap_or(SessionEndReason::Revoked);
                        slot.release_control_if_owner(
                            &viewer.viewer_id,
                            session_end_reason_code(reason),
                        );
                        let epoch = slot.current_control_epoch();
                        close_with_error(
                            &mut ws,
                            "unauthorized",
                            session_end_message(reason, is_mobile),
                            Some(epoch),
                        ).await;
                        break;
                    };
                    let new_scope = match resolved_scope {
                        RecallProjectScope::Unrestricted if current_scope.is_restricted() => {
                            RecallProjectScope::Projects(Vec::new())
                        }
                        other => other,
                    };
                    current_scope = new_scope;
                    if !session_allows_surface(&db, &slot.session_id, &current_scope).await {
                        slot.release_control_if_owner(
                            &viewer.viewer_id,
                            LIVE_SURFACE_ERROR_FORBIDDEN,
                        );
                        let epoch = slot.current_control_epoch();
                        close_with_error(
                            &mut ws,
                            LIVE_SURFACE_ERROR_FORBIDDEN,
                            "Live surface is outside allowed project scope.",
                            Some(epoch),
                        ).await;
                        break;
                    }
                }
            }
            incoming = ws.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        let msg = match serde_json::from_str::<LiveSurfaceClientMessage>(&txt) {
                            Ok(parsed) => parsed,
                            Err(err) => {
                                let epoch = slot.current_control_epoch();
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
                            mobile_session_id.as_deref(),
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
            ev = control_rx.recv() => {
                match ev {
                    Ok(LiveSurfaceBroadcast::Event(mut event)) => {
                        match event {
                            LiveSurfaceServerMessage::State(ref state_ev) => {
                                if state_ev.state == LiveSurfaceState::Paused
                                    && is_server_forced_pause(state_ev.pause_reason)
                                {
                                    viewer.apply_server_forced_pause(state_ev.generation);
                                } else if state_ev.state == LiveSurfaceState::Live {
                                    viewer.clear_server_forced_pause(state_ev.generation);
                                }
                            }
                            LiveSurfaceServerMessage::ControlChanged(ref mut ctrl)
                                if !viewer.can_control =>
                            {
                                ctrl.can_control = false;
                            }
                            _ => {}
                        }
                        if send_server_msg(&mut ws, &event).await.is_err() {
                            break;
                        }
                    }
                    Ok(LiveSurfaceBroadcast::ViewerReplaced { viewer_id, reason, .. }) => {
                        if viewer_id == viewer.viewer_id {
                            let epoch = slot.current_control_epoch();
                            close_with_error(
                                &mut ws,
                                LIVE_SURFACE_ERROR_VIEWER_LIMIT,
                                &reason,
                                Some(epoch),
                            ).await;
                            break;
                        }
                    }
                    Ok(LiveSurfaceBroadcast::SessionRevoked { viewer_id, reason_code, message }) => {
                        if viewer_id == viewer.viewer_id {
                            let epoch = slot.current_control_epoch();
                            close_with_error(
                                &mut ws,
                                &reason_code,
                                &message,
                                Some(epoch),
                            ).await;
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
                        if resync_after_lag(
                            &mut ws,
                            &slot,
                            &mut viewer,
                            session_subscription.as_ref(),
                            is_mobile,
                        ).await {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            frame_res = frame_rx.changed() => {
                if frame_res.is_err() {
                    break;
                }
                let packet = frame_rx.borrow_and_update().clone();
                if let Some(packet) = packet
                    && let Some(bytes) = viewer.on_frame(packet.header, packet.payload)
                    && ws.send(Message::Binary(bytes.into())).await.is_err()
                {
                    break;
                }
            }
        }
    }

    guard.armed = false;
    manager.unregister_viewer(&slot, &viewer.viewer_id);
}

async fn resync_after_lag(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    slot: &Arc<LiveSurfaceSlot>,
    viewer: &mut LiveSurfaceViewer,
    session_subscription: Option<&SessionSubscription>,
    is_mobile: bool,
) -> bool {
    match slot.resync_snapshot(&viewer.viewer_id, viewer.can_control) {
        ResyncSnapshot::Closed {
            surface_id,
            generation,
            reason_code,
            message,
        } => {
            let _ = send_server_msg(
                ws,
                &LiveSurfaceServerMessage::Ended(LiveSurfaceEndedEvent {
                    surface_id,
                    generation,
                    reason_code: Some(reason_code),
                    message: Some(message),
                }),
            )
            .await;
            let _ = ws.close(None).await;
            true
        }
        ResyncSnapshot::Evicted {
            reason,
            control_epoch,
        } => {
            if let Some(end_reason) = session_subscription.and_then(SessionSubscription::end_reason)
            {
                close_with_error(
                    ws,
                    "unauthorized",
                    session_end_message(end_reason, is_mobile),
                    Some(control_epoch),
                )
                .await;
                return true;
            }
            let _ = send_error(
                ws,
                LIVE_SURFACE_ERROR_VIEWER_LIMIT,
                &reason,
                Some(control_epoch),
                None,
            )
            .await;
            let _ = ws.close(None).await;
            true
        }
        ResyncSnapshot::Active {
            state,
            control,
            server_forced_pause,
        } => {
            if let Some(end_reason) = session_subscription.and_then(SessionSubscription::end_reason)
            {
                slot.release_control_if_owner(
                    &viewer.viewer_id,
                    session_end_reason_code(end_reason),
                );
                close_with_error(
                    ws,
                    "unauthorized",
                    session_end_message(end_reason, is_mobile),
                    Some(slot.current_control_epoch()),
                )
                .await;
                return true;
            }
            if server_forced_pause {
                viewer.apply_server_forced_pause(state.generation);
            } else {
                viewer.clear_server_forced_pause(state.generation);
                viewer.reset_generation(state.generation);
            }
            if send_server_msg(ws, &LiveSurfaceServerMessage::State(state))
                .await
                .is_err()
            {
                return true;
            }
            send_server_msg(ws, &LiveSurfaceServerMessage::ControlChanged(control))
                .await
                .is_err()
        }
    }
}

async fn handle_client_message(
    ws: &mut WebSocketStream<TokioIo<Upgraded>>,
    manager: &Arc<LiveSurfaceSessionManager>,
    slot: &Arc<LiveSurfaceSlot>,
    viewer: &mut LiveSurfaceViewer,
    msg: LiveSurfaceClientMessage,
    mobile_session_id: Option<&str>,
    input_sink: Option<&Arc<dyn crate::live_surface_sessions::LiveSurfaceInputSink>>,
) -> bool {
    match msg {
        LiveSurfaceClientMessage::Hello(hello) => {
            if let Err(err) = hello.validate() {
                let epoch = slot.current_control_epoch();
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
                let epoch = slot.current_control_epoch();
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
            let requested_mode = if viewer.actor.starts_with("mobile:") {
                LiveSurfaceViewerMode::MobileSingle
            } else {
                hello.viewer_mode
            };
            manager.update_viewer_mode(
                slot,
                viewer,
                requested_mode,
                mobile_session_id.map(ToString::to_string),
            );
            false
        }
        LiveSurfaceClientMessage::Watch(watch) => {
            if let Err(err) = watch.validate() {
                let epoch = slot.current_control_epoch();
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
                let epoch = slot.current_control_epoch();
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
            if let Err(err_event) = manager.set_viewer_paused(slot, viewer, false, None) {
                return send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err();
            }
            false
        }
        LiveSurfaceClientMessage::Configure(cfg) => {
            if let Err(err) = cfg.validate() {
                let epoch = slot.current_control_epoch();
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
                let epoch = slot.current_control_epoch();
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
            if let Err(err_event) = manager.set_viewer_paused(slot, viewer, true, pause.reason) {
                return send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err();
            }
            false
        }
        LiveSurfaceClientMessage::Resume(_) => {
            if let Err(err_event) = manager.set_viewer_paused(slot, viewer, false, None) {
                return send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err();
            }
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
                let epoch = slot.current_control_epoch();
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
                let epoch = slot.current_control_epoch();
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
            match slot.claim_control(&viewer.viewer_id, viewer.can_control, &req) {
                Ok(_) => false,
                Err(err_event) => send_server_msg(ws, &LiveSurfaceServerMessage::Error(err_event))
                    .await
                    .is_err(),
            }
        }
        LiveSurfaceClientMessage::ControlRelease(req) => {
            if !viewer.can_control {
                let epoch = slot.current_control_epoch();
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
            match slot.release_control(&viewer.viewer_id, viewer.can_control, &req) {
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
