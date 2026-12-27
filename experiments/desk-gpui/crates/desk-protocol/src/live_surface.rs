use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use af_protocol::live_surface::{
    CAP_LIVE_ANDROID, CAP_LIVE_CHROME, CAP_LIVE_IOS, CAP_LIVE_REMOTE_CONTROL, CAP_LIVE_SURFACE,
    ControlAcquire, ControlEpochEvent, ControlInput, ControlRelease, CreateLiveSurfaceRequest,
    ErrorEvent, FrameAck, FramePacer, LEGACY_BROWSER_WS_PATH, LIVE_SURFACE_CAPABILITY_KEYS,
    LIVE_SURFACE_CONTRACT_SCHEMA, LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS,
    LIVE_SURFACE_ERROR_CONTROL_NOT_HELD, LIVE_SURFACE_ERROR_DEVICE_LOCKED,
    LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_INVALID_INPUT,
    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN, LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH,
    LIVE_SURFACE_ERROR_TICKET_INVALID, LIVE_SURFACE_ERROR_VIEWER_LIMIT,
    LIVE_SURFACE_FRAME_HEADER_LEN, LIVE_SURFACE_FRAME_MAGIC, LIVE_SURFACE_FRAME_VERSION,
    LIVE_SURFACE_IDLE_CAPTURE_STOP_MS, LIVE_SURFACE_MAX_FPS, LIVE_SURFACE_MAX_FRAME_BYTES,
    LIVE_SURFACE_MAX_ID_LEN, LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER,
    LIVE_SURFACE_MAX_TEXT_BYTES, LIVE_SURFACE_MAX_URL_LEN, LIVE_SURFACE_MIN_FPS,
    LIVE_SURFACE_MOBILE_MAX_OPEN_DEVICES, LIVE_SURFACE_TICKET_SCOPE, LIVE_SURFACE_WS_PATH,
    LiveSurfaceActionCapabilities, LiveSurfaceClientMessage, LiveSurfaceClose,
    LiveSurfaceConfigure, LiveSurfaceControlOwnerKind, LiveSurfaceEndedEvent,
    LiveSurfaceFrameCodec, LiveSurfaceFrameHeader, LiveSurfaceGeometry, LiveSurfaceGeometryEvent,
    LiveSurfaceHello, LiveSurfaceInputAckEvent, LiveSurfaceInputAction, LiveSurfaceKey,
    LiveSurfaceKind, LiveSurfaceListResponse, LiveSurfaceNormalizedPoint, LiveSurfacePause,
    LiveSurfacePauseReason, LiveSurfaceReadyEvent, LiveSurfaceResume, LiveSurfaceServerMessage,
    LiveSurfaceState, LiveSurfaceSummary, LiveSurfaceTicketResponse, LiveSurfaceViewerMode,
    LiveSurfaceWatch, SurfaceStateEvent, decode_live_surface_frame,
};
use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use url::{Url, form_urlencoded};

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

pub const LIVE_SURFACE_ERROR_IN_USE: &str = "in_use";
pub const LIVE_SURFACE_ERROR_SESSION_ARCHIVED: &str = "session_archived";
pub const LIVE_SURFACE_ERROR_PROJECT_ARCHIVED: &str = "project_archived";
pub const LIVE_SURFACE_ERROR_CLOSED: &str = "live_surface_closed";
pub const LIVE_SURFACE_ERROR_NOT_FOUND: &str = "live_surface_not_found";
pub const LIVE_SURFACE_ERROR_LIMIT_EXCEEDED: &str = "live_surface_limit_exceeded";
pub const LIVE_SURFACE_ERROR_SERVER_SHUTTING_DOWN: &str = "server_shutting_down";

const LIVE_SURFACE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const LIVE_SURFACE_EVENT_CHANNEL_CAPACITY: usize = 64;
const LIVE_SURFACE_CONTROL_CHANNEL_CAPACITY: usize = 64;
const LIVE_SURFACE_CLOSE_FLUSH_TIMEOUT: Duration = Duration::from_millis(150);
const LIVE_SURFACE_CLOSED_SEND_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSurfaceDeleteResponse {
    pub deleted: bool,
    pub surface_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveSurfaceApiErrorKind {
    InUse,
    SessionArchived,
    ProjectArchived,
    SurfaceClosed,
    Forbidden,
    Unauthorized,
    NotFound,
    InvalidInput,
    RateLimited,
    ServerShuttingDown,
    Other,
}

pub fn classify_live_surface_error(err: &DeskError) -> LiveSurfaceApiErrorKind {
    match err {
        DeskError::HttpStatus { status, .. } => {
            let code = err.api_error_code();
            match (*status, code.as_deref()) {
                (409, Some(LIVE_SURFACE_ERROR_IN_USE)) => LiveSurfaceApiErrorKind::InUse,
                (409, Some(LIVE_SURFACE_ERROR_SESSION_ARCHIVED)) => {
                    LiveSurfaceApiErrorKind::SessionArchived
                }
                (409, Some(LIVE_SURFACE_ERROR_PROJECT_ARCHIVED)) => {
                    LiveSurfaceApiErrorKind::ProjectArchived
                }
                (409, Some(LIVE_SURFACE_ERROR_CLOSED)) => LiveSurfaceApiErrorKind::SurfaceClosed,
                (403, _) => LiveSurfaceApiErrorKind::Forbidden,
                (401, _) => LiveSurfaceApiErrorKind::Unauthorized,
                (404, _) => LiveSurfaceApiErrorKind::NotFound,
                (400 | 422, _) => LiveSurfaceApiErrorKind::InvalidInput,
                (429, _) => LiveSurfaceApiErrorKind::RateLimited,
                (503, Some(LIVE_SURFACE_ERROR_SERVER_SHUTTING_DOWN)) => {
                    LiveSurfaceApiErrorKind::ServerShuttingDown
                }
                _ => LiveSurfaceApiErrorKind::Other,
            }
        }
        DeskError::SessionRevoked => LiveSurfaceApiErrorKind::Unauthorized,
        DeskError::InvalidConfig(_) => LiveSurfaceApiErrorKind::InvalidInput,
        _ => LiveSurfaceApiErrorKind::Other,
    }
}

pub fn live_surface_error_message_ko(err: &DeskError) -> String {
    match classify_live_surface_error(err) {
        LiveSurfaceApiErrorKind::InUse => {
            "다른 대화에서 이미 이 기기를 사용 중이에요. 기존 화면을 닫은 뒤 다시 시도해 주세요."
                .to_owned()
        }
        LiveSurfaceApiErrorKind::SessionArchived => {
            "보관된 대화에서는 실시간 실행 화면을 열 수 없어요.".to_owned()
        }
        LiveSurfaceApiErrorKind::ProjectArchived => {
            "보관된 프로젝트에서는 실시간 실행 화면을 열 수 없어요.".to_owned()
        }
        LiveSurfaceApiErrorKind::SurfaceClosed => "실행 화면이 이미 닫혔어요.".to_owned(),
        LiveSurfaceApiErrorKind::Forbidden => {
            "이 세션에서는 실시간 실행 화면을 조작할 권한이 없어요.".to_owned()
        }
        LiveSurfaceApiErrorKind::Unauthorized => {
            "실행 화면 연결이 만료되었거나 권한이 없어요. 다시 연결해 주세요.".to_owned()
        }
        LiveSurfaceApiErrorKind::NotFound => "실행 화면이나 대화를 찾을 수 없어요.".to_owned(),
        LiveSurfaceApiErrorKind::InvalidInput => "실행 화면 요청 값이 올바르지 않아요.".to_owned(),
        LiveSurfaceApiErrorKind::RateLimited => {
            "동시에 열 수 있는 실행 화면 수 상한에 도달했어요.".to_owned()
        }
        LiveSurfaceApiErrorKind::ServerShuttingDown => {
            "서버가 종료 중이어서 실행 화면을 열 수 없어요.".to_owned()
        }
        LiveSurfaceApiErrorKind::Other => match err {
            DeskError::Transport(_) => {
                "실행 화면 서버와 연결하지 못했어요. 잠시 후 다시 시도해 주세요.".to_owned()
            }
            DeskError::Protocol(_) | DeskError::Decode(_) => {
                "실행 화면 응답 형식을 확인할 수 없어요.".to_owned()
            }
            _ => "실행 화면을 불러오지 못했어요. 다시 시도해 주세요.".to_owned(),
        },
    }
}

pub fn live_surface_error_message_en(err: &DeskError) -> String {
    match classify_live_surface_error(err) {
        LiveSurfaceApiErrorKind::InUse => {
            "Another chat is already using this device. Close that screen and try again."
        }
        LiveSurfaceApiErrorKind::SessionArchived => {
            "The live screen can't open in an archived chat."
        }
        LiveSurfaceApiErrorKind::ProjectArchived => {
            "The live screen can't open in an archived project."
        }
        LiveSurfaceApiErrorKind::SurfaceClosed => "The live screen is already closed.",
        LiveSurfaceApiErrorKind::Forbidden => {
            "This session isn't allowed to control the live screen."
        }
        LiveSurfaceApiErrorKind::Unauthorized => {
            "The live screen connection expired or isn't allowed. Reconnect."
        }
        LiveSurfaceApiErrorKind::NotFound => "The live screen or chat was not found.",
        LiveSurfaceApiErrorKind::InvalidInput => "The live screen request is not valid.",
        LiveSurfaceApiErrorKind::RateLimited => {
            "The limit on live screens open at the same time was reached."
        }
        LiveSurfaceApiErrorKind::ServerShuttingDown => {
            "The server is shutting down, so the live screen can't open."
        }
        LiveSurfaceApiErrorKind::Other => match err {
            DeskError::Transport(_) => {
                "Couldn't connect to the live screen server. Try again shortly."
            }
            DeskError::Protocol(_) | DeskError::Decode(_) => {
                "The live screen response has an unexpected format."
            }
            _ => "Couldn't load the live screen. Try again.",
        },
    }
    .to_owned()
}

pub fn sanitize_live_surface_message(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = find_ticket_param(rest) {
        out.push_str(&rest[..idx]);
        let after = &rest[idx..];
        let val_end = after
            .find(['&', ' ', '\t', '\r', '\n', '"', '\'', '<', '>'])
            .unwrap_or(after.len());
        out.push_str("[redacted]");
        rest = &after[val_end..];
    }
    out.push_str(rest);
    out.chars()
        .filter(|ch| !ch.is_control() || *ch == ' ')
        .collect::<String>()
        .trim()
        .to_owned()
}

fn find_ticket_param(input: &str) -> Option<usize> {
    let lower = input.to_ascii_lowercase();
    ["?ticket=", "&ticket="]
        .into_iter()
        .filter_map(|needle| lower.find(needle).map(|pos| pos + needle.len()))
        .min()
}

pub fn validate_live_surface_id(raw: &str) -> Result<(), DeskError> {
    if raw.is_empty()
        || raw.len() > LIVE_SURFACE_MAX_ID_LEN
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(DeskError::InvalidConfig(
            "invalid live surface identifier".to_owned(),
        ));
    }
    Ok(())
}

pub fn build_live_surface_ws_path(ticket: &LiveSurfaceTicketResponse) -> Result<String, DeskError> {
    validate_live_surface_id(&ticket.surface_id)?;
    if !ticket.has_dedicated_scope() {
        return Err(DeskError::Protocol(
            "live surface ticket missing dedicated scope".to_owned(),
        ));
    }
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("surfaceId", &ticket.surface_id)
        .append_pair("ticket", &ticket.ticket)
        .finish();
    Ok(format!("{LIVE_SURFACE_WS_PATH}?{query}"))
}

impl DeskClient {
    pub async fn list_live_surfaces(
        &self,
        session_id: &str,
    ) -> Result<LiveSurfaceListResponse, DeskError> {
        validate_live_surface_id(session_id)?;
        let url = self.live_surface_url(&["sessions", session_id, "live-surfaces"])?;
        self.get_url_json(url).await
    }

    pub async fn create_live_surface(
        &self,
        session_id: &str,
        request: &CreateLiveSurfaceRequest,
    ) -> Result<LiveSurfaceSummary, DeskError> {
        validate_live_surface_id(session_id)?;
        request.validate().map_err(DeskError::InvalidConfig)?;
        let url = self.live_surface_url(&["sessions", session_id, "live-surfaces"])?;
        self.post_url_json(url, request).await
    }

    pub async fn get_live_surface(
        &self,
        surface_id: &str,
    ) -> Result<LiveSurfaceSummary, DeskError> {
        validate_live_surface_id(surface_id)?;
        let url = self.live_surface_url(&["live-surfaces", surface_id])?;
        self.get_url_json(url).await
    }

    pub async fn delete_live_surface(
        &self,
        surface_id: &str,
    ) -> Result<LiveSurfaceDeleteResponse, DeskError> {
        validate_live_surface_id(surface_id)?;
        let url = self.live_surface_url(&["live-surfaces", surface_id])?;
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(sanitize_live_surface_message(&err.to_string())))?;
        decode_json_response(response).await
    }

    pub async fn issue_live_surface_ticket(
        &self,
        surface_id: &str,
    ) -> Result<LiveSurfaceTicketResponse, DeskError> {
        validate_live_surface_id(surface_id)?;
        let url = self.live_surface_url(&["live-surfaces", surface_id, "ticket"])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(sanitize_live_surface_message(&err.to_string())))?;
        let ticket: LiveSurfaceTicketResponse = decode_json_response(response).await?;
        if ticket.surface_id != surface_id {
            return Err(DeskError::Protocol(
                "live surface ticket surfaceId mismatch".to_owned(),
            ));
        }
        if !ticket.has_dedicated_scope() {
            return Err(DeskError::Protocol(
                "live surface ticket missing dedicated scope".to_owned(),
            ));
        }
        Ok(ticket)
    }

    fn live_surface_url(&self, segments: &[&str]) -> Result<Url, DeskError> {
        let mut url = self.config().http_url("api")?;
        let mut path = url.path_segments_mut().map_err(|()| {
            DeskError::InvalidConfig("live surface URL cannot be a base".to_owned())
        })?;
        for segment in segments {
            validate_live_surface_id(segment)?;
            path.push(segment);
        }
        drop(path);
        Ok(url)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveSurfaceStreamEvent {
    Connected,
    ServerMessage(LiveSurfaceServerMessage),
    Frame {
        header: LiveSurfaceFrameHeader,
        payload: Vec<u8>,
    },
    Closed {
        reason: String,
    },
    Error(String),
}

enum OutboundLiveSurfaceCommand {
    Message(LiveSurfaceClientMessage),
}

#[derive(Debug)]
pub struct LiveSurfaceStream {
    surface_id: String,
    control_tx: mpsc::Sender<OutboundLiveSurfaceCommand>,
    pending_scroll: Arc<Mutex<Option<ControlInput>>>,
    scroll_notify: Arc<Notify>,
    close_signal: Arc<Notify>,
    closed: Arc<AtomicBool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl LiveSurfaceStream {
    pub async fn connect(
        client: &DeskClient,
        ticket: &LiveSurfaceTicketResponse,
        viewer_mode: LiveSurfaceViewerMode,
        max_fps: u8,
    ) -> Result<(Self, mpsc::Receiver<LiveSurfaceStreamEvent>), DeskError> {
        let path_and_query = build_live_surface_ws_path(ticket)?;
        let hello = LiveSurfaceClientMessage::Hello(LiveSurfaceHello {
            surface_id: ticket.surface_id.clone(),
            viewer_mode,
            max_fps: Some(max_fps),
        });
        hello.validate().map_err(DeskError::InvalidConfig)?;
        let watch = LiveSurfaceClientMessage::Watch(LiveSurfaceWatch {
            surface_id: ticket.surface_id.clone(),
        });
        watch.validate().map_err(DeskError::InvalidConfig)?;

        let request = client.build_ws_request(&path_and_query)?;
        let (ws_stream, _) =
            tokio::time::timeout(LIVE_SURFACE_CONNECT_TIMEOUT, connect_async(request))
                .await
                .map_err(|_| {
                    DeskError::Transport("live surface WebSocket connect timed out".to_owned())
                })?
                .map_err(|err| {
                    DeskError::Transport(sanitize_live_surface_message(&err.to_string()))
                })?;

        let (mut sink, mut source) = ws_stream.split();
        let hello_json = serde_json::to_string(&hello)?;
        let watch_json = serde_json::to_string(&watch)?;
        sink.send(Message::Text(hello_json.into()))
            .await
            .map_err(|err| DeskError::Transport(sanitize_live_surface_message(&err.to_string())))?;
        sink.send(Message::Text(watch_json.into()))
            .await
            .map_err(|err| DeskError::Transport(sanitize_live_surface_message(&err.to_string())))?;

        let (event_tx, event_rx) = mpsc::channel(LIVE_SURFACE_EVENT_CHANNEL_CAPACITY);
        let (control_tx, mut control_rx) = mpsc::channel(LIVE_SURFACE_CONTROL_CHANNEL_CAPACITY);
        let pending_scroll = Arc::new(Mutex::new(None::<ControlInput>));
        let scroll_notify = Arc::new(Notify::new());
        let close_signal = Arc::new(Notify::new());
        let closed = Arc::new(AtomicBool::new(false));
        let _ = event_tx.try_send(LiveSurfaceStreamEvent::Connected);

        let task_scroll = Arc::clone(&pending_scroll);
        let task_scroll_notify = Arc::clone(&scroll_notify);
        let task_close_signal = Arc::clone(&close_signal);
        let task_closed = Arc::clone(&closed);
        let task = tokio::spawn(async move {
            let close_reason = loop {
                tokio::select! {
                    biased;
                    () = task_close_signal.notified() => {
                        let _ = tokio::time::timeout(LIVE_SURFACE_CLOSE_FLUSH_TIMEOUT, async {
                            if let Ok(payload) = serde_json::to_string(&LiveSurfaceClientMessage::Close(LiveSurfaceClose {
                                reason: Some("client_closed".to_owned()),
                            })) {
                                let _ = sink.send(Message::Text(payload.into())).await;
                            }
                            let _ = sink.close().await;
                        }).await;
                        return;
                    }
                    maybe_cmd = control_rx.recv() => {
                        match maybe_cmd {
                            Some(OutboundLiveSurfaceCommand::Message(msg)) => {
                                if matches!(msg, LiveSurfaceClientMessage::ControlInput(_))
                                    && let Some(scroll) = task_scroll.lock().ok().and_then(|mut guard| guard.take())
                                    && let Ok(scroll_payload) = serde_json::to_string(&LiveSurfaceClientMessage::ControlInput(scroll))
                                    && sink.send(Message::Text(scroll_payload.into())).await.is_err()
                                {
                                    break "send_failed";
                                }
                                if let Ok(payload) = serde_json::to_string(&msg)
                                    && sink.send(Message::Text(payload.into())).await.is_err()
                                {
                                    break "send_failed";
                                }
                            }
                            None => {
                                let _ = tokio::time::timeout(LIVE_SURFACE_CLOSE_FLUSH_TIMEOUT, async {
                                    let _ = sink.close().await;
                                }).await;
                                return;
                            }
                        }
                    }
                    () = task_scroll_notify.notified() => {
                        let next_scroll = task_scroll
                            .lock()
                            .ok()
                            .and_then(|mut guard| guard.take());
                        if let Some(input) = next_scroll
                            && let Ok(payload) = serde_json::to_string(&LiveSurfaceClientMessage::ControlInput(input))
                            && sink.send(Message::Text(payload.into())).await.is_err()
                        {
                            break "send_failed";
                        }
                    }
                    maybe_msg = source.next() => {
                        if task_closed.load(Ordering::Acquire) {
                            return;
                        }
                        match maybe_msg {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(parsed) = serde_json::from_str::<LiveSurfaceServerMessage>(&text) {
                                    if matches!(parsed, LiveSurfaceServerMessage::Unknown) {
                                        continue;
                                    }
                                    let _ = event_tx.send(LiveSurfaceStreamEvent::ServerMessage(parsed)).await;
                                }
                            }
                            Some(Ok(Message::Binary(bytes))) => {
                                if let Ok((header, payload)) = decode_live_surface_frame(&bytes) {
                                    let event = LiveSurfaceStreamEvent::Frame {
                                        header,
                                        payload: payload.to_vec(),
                                    };
                                    if let Err(err) = event_tx.try_send(event) {
                                        match err {
                                            mpsc::error::TrySendError::Full(_) => {
                                                let ack = LiveSurfaceClientMessage::FrameAck(FrameAck {
                                                    generation: header.generation,
                                                    frame_seq: header.frame_seq,
                                                    dropped_since_last: Some(1),
                                                });
                                                if let Ok(payload) = serde_json::to_string(&ack)
                                                    && sink.send(Message::Text(payload.into())).await.is_err()
                                                {
                                                    break "send_failed";
                                                }
                                            }
                                            mpsc::error::TrySendError::Closed(_) => {
                                                return;
                                            }
                                        }
                                    }
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => {
                                break "remote_closed";
                            }
                            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
                            Some(Err(err)) => {
                                let _ = tokio::time::timeout(
                                    LIVE_SURFACE_CLOSED_SEND_TIMEOUT,
                                    event_tx.send(LiveSurfaceStreamEvent::Error(
                                        sanitize_live_surface_message(&err.to_string()),
                                    )),
                                )
                                .await;
                                break "socket_error";
                            }
                        }
                    }
                }
            };
            if !task_closed.load(Ordering::Acquire) {
                let _ = tokio::time::timeout(
                    LIVE_SURFACE_CLOSED_SEND_TIMEOUT,
                    event_tx.send(LiveSurfaceStreamEvent::Closed {
                        reason: close_reason.to_owned(),
                    }),
                )
                .await;
            }
        });

        Ok((
            Self {
                surface_id: ticket.surface_id.clone(),
                control_tx,
                pending_scroll,
                scroll_notify,
                close_signal,
                closed,
                task: Some(task),
            },
            event_rx,
        ))
    }

    pub fn surface_id(&self) -> &str {
        &self.surface_id
    }

    pub fn send(&self, message: LiveSurfaceClientMessage) -> Result<(), DeskError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(DeskError::Transport(
                "live surface stream closed".to_owned(),
            ));
        }
        message.validate().map_err(DeskError::InvalidConfig)?;
        if let LiveSurfaceClientMessage::ControlInput(ref input) = message
            && let LiveSurfaceInputAction::Scroll {
                point,
                delta_x,
                delta_y,
            } = input.action
        {
            if let Ok(mut guard) = self.pending_scroll.lock() {
                if let Some(prev) = guard.as_mut()
                    && prev.control_epoch == input.control_epoch
                    && let LiveSurfaceInputAction::Scroll {
                        point: prev_point,
                        delta_x: prev_dx,
                        delta_y: prev_dy,
                    } = &mut prev.action
                {
                    *prev_point = point;
                    *prev_dx += delta_x;
                    *prev_dy += delta_y;
                    prev.input_id = input.input_id.clone();
                } else {
                    *guard = Some(input.clone());
                }
            }
            self.scroll_notify.notify_one();
            return Ok(());
        }
        self.control_tx
            .try_send(OutboundLiveSurfaceCommand::Message(message))
            .map_err(|_| DeskError::Transport("live surface stream busy or closed".to_owned()))
    }

    pub fn send_frame_ack(
        &self,
        generation: u64,
        frame_seq: u64,
        dropped_since_last: Option<u32>,
    ) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::FrameAck(FrameAck {
            generation,
            frame_seq,
            dropped_since_last,
        }))
    }

    pub fn claim_control(
        &self,
        request_id: &str,
        expected_epoch: Option<u64>,
    ) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::ControlAcquire(ControlAcquire {
            request_id: request_id.to_owned(),
            expected_epoch,
        }))
    }

    pub fn release_control(&self, control_epoch: u64) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::ControlRelease(ControlRelease {
            control_epoch,
        }))
    }

    pub fn send_input(&self, input: ControlInput) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::ControlInput(input))
    }

    pub fn pause(&self, reason: Option<LiveSurfacePauseReason>) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::Pause(LiveSurfacePause { reason }))
    }

    pub fn resume(&self) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::Resume(LiveSurfaceResume {}))
    }

    pub fn configure(&self, cfg: LiveSurfaceConfigure) -> Result<(), DeskError> {
        self.send(LiveSurfaceClientMessage::Configure(cfg))
    }

    pub fn close(mut self) {
        self.closed.store(true, Ordering::Release);
        self.close_signal.notify_one();
        let _ = self.task.take();
    }
}

impl Drop for LiveSurfaceStream {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.close_signal.notify_one();
        let _ = self.task.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DeskConfig;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::accept_async;

    struct Exchange {
        request_line: &'static str,
        request: Option<Value>,
        status: &'static str,
        response: Value,
    }

    async fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
        let mut buf = Vec::new();
        let body_start = loop {
            assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
            if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let headers = String::from_utf8(buf[..body_start].to_vec()).unwrap();
        let body_len = headers
            .to_ascii_lowercase()
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |len| len.parse::<usize>().unwrap());
        while buf.len() < body_start + body_len {
            assert_ne!(stream.read_buf(&mut buf).await.unwrap(), 0);
        }
        (headers, buf.split_off(body_start))
    }

    async fn client_for(exchanges: Vec<Exchange>) -> (DeskClient, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for exchange in exchanges {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (headers, body) = read_request(&mut stream).await;
                assert_eq!(
                    headers.lines().next(),
                    Some(format!("{} HTTP/1.1", exchange.request_line).as_str())
                );
                if let Some(expected) = exchange.request {
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
                } else {
                    assert!(body.is_empty());
                }
                let encoded = serde_json::to_vec(&exchange.response).unwrap();
                let resp = format!(
                    "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    exchange.status,
                    encoded.len()
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
                stream.write_all(&encoded).await.unwrap();
            }
        });
        let client = DeskClient::new(
            DeskConfig::new(format!("http://{addr}"), "live-surface-test-token").unwrap(),
        )
        .unwrap();
        (client, server)
    }

    #[test]
    fn fail_closed_decoding_maps_unknown_variants_and_rejects_bad_ticket_scope() {
        let kind: LiveSurfaceKind = serde_json::from_value(json!("future_device")).unwrap();
        assert_eq!(kind, LiveSurfaceKind::Unknown);
        let state: LiveSurfaceState = serde_json::from_value(json!("future_state")).unwrap();
        assert_eq!(state, LiveSurfaceState::Unknown);
        let event: LiveSurfaceServerMessage =
            serde_json::from_value(json!({ "type": "future.event", "extra": 1 })).unwrap();
        assert_eq!(event, LiveSurfaceServerMessage::Unknown);

        let bad_ticket = LiveSurfaceTicketResponse {
            surface_id: "surf-1".to_owned(),
            ticket: "lst_abc12345".to_owned(),
            ws_path: "/ws".to_owned(),
            expires_at: "2026-12-27T00:00:30Z".to_owned(),
            ttl_secs: 30,
            ticket_scope: "general_ws".to_owned(),
            can_control: true,
        };
        assert!(build_live_surface_ws_path(&bad_ticket).is_err());

        let good_ticket = LiveSurfaceTicketResponse {
            ws_path: "/ws/live-surface?surfaceId=surf-1".to_owned(),
            ticket_scope: LIVE_SURFACE_TICKET_SCOPE.to_owned(),
            ..bad_ticket
        };
        assert_eq!(
            build_live_surface_ws_path(&good_ticket).unwrap(),
            "/ws/live-surface?surfaceId=surf-1&ticket=lst_abc12345"
        );
    }

    #[test]
    fn error_mapping_returns_plain_korean_and_redacts_tickets() {
        let cases = [
            (409, "in_use", LiveSurfaceApiErrorKind::InUse, "사용 중"),
            (
                409,
                "session_archived",
                LiveSurfaceApiErrorKind::SessionArchived,
                "보관된 대화",
            ),
            (
                409,
                "project_archived",
                LiveSurfaceApiErrorKind::ProjectArchived,
                "보관된 프로젝트",
            ),
            (
                403,
                "forbidden",
                LiveSurfaceApiErrorKind::Forbidden,
                "권한이 없어요",
            ),
            (
                401,
                "invalid_live_surface_ticket",
                LiveSurfaceApiErrorKind::Unauthorized,
                "만료되었거나",
            ),
            (
                503,
                "server_shutting_down",
                LiveSurfaceApiErrorKind::ServerShuttingDown,
                "종료 중",
            ),
        ];
        for (status, code, expected_kind, expected_snippet) in cases {
            let err = DeskError::HttpStatus {
                status,
                message: json!({
                    "error": {
                        "code": code,
                        "message": "SECRET_RAW_DETAIL?ticket=lst_supersecret"
                    }
                })
                .to_string(),
            };
            assert_eq!(classify_live_surface_error(&err), expected_kind);
            let msg = live_surface_error_message_ko(&err);
            assert!(msg.contains(expected_snippet), "got: {msg}");
            assert!(!msg.contains("SECRET_RAW_DETAIL"));
            assert!(!msg.contains("lst_supersecret"));
        }

        let redacted = sanitize_live_surface_message(
            "failed ws://127.0.0.1/ws/live-surface?surfaceId=s1&ticket=lst_secret999\nboom",
        );
        assert!(!redacted.contains("lst_secret999"));
        assert!(redacted.contains("&ticket=[redacted]"));
        assert!(!redacted.contains('\n'));

        let multi = sanitize_live_surface_message(
            "a&ticket=first_secret&next=https://x?ticket=second_secret&ok=1",
        );
        assert!(!multi.contains("first_secret"));
        assert!(!multi.contains("second_secret"));
        assert_eq!(
            multi,
            "a&ticket=[redacted]&next=https://x?ticket=[redacted]&ok=1"
        );
    }

    #[tokio::test]
    async fn rest_endpoints_match_server_wire_contract() {
        let summary = json!({
            "surfaceId": "surf-android-1",
            "sessionId": "sess-1",
            "kind": "android",
            "state": "live",
            "displayName": "Pixel 9",
            "subtitle": "emulator-5554",
            "actions": {
                "tap": true,
                "swipe": true,
                "unicodeText": false,
                "home": true,
                "back": true,
                "enter": true
            },
            "controlEpoch": 1,
            "controlOwner": "none",
            "canControl": true,
            "activeViewers": 0,
            "generation": 1
        });
        let list_json = json!({
            "surfaces": [summary],
            "mobileSingleSurfaceEnforced": true
        });
        let ticket_json = json!({
            "surfaceId": "surf-android-1",
            "ticket": "lst_0123456789abcdef",
            "wsPath": "/ws/live-surface?surfaceId=surf-android-1",
            "expiresAt": "2026-12-27T00:00:30Z",
            "ttlSecs": 30,
            "ticketScope": "live_surface",
            "canControl": true
        });
        let delete_json = json!({
            "deleted": true,
            "surfaceId": "surf-android-1"
        });
        let conflict_json = json!({
            "error": {
                "code": "in_use",
                "message": "Target device is already in use"
            }
        });

        let (client, server) = client_for(vec![
            Exchange {
                request_line: "GET /api/sessions/sess-1/live-surfaces",
                request: None,
                status: "200 OK",
                response: list_json,
            },
            Exchange {
                request_line: "POST /api/sessions/sess-1/live-surfaces",
                request: Some(json!({
                    "kind": "android",
                    "targetId": "emulator-5554",
                    "viewerMode": "pip",
                    "maxFps": 15
                })),
                status: "201 Created",
                response: summary.clone(),
            },
            Exchange {
                request_line: "GET /api/live-surfaces/surf-android-1",
                request: None,
                status: "200 OK",
                response: summary,
            },
            Exchange {
                request_line: "POST /api/live-surfaces/surf-android-1/ticket",
                request: None,
                status: "200 OK",
                response: ticket_json,
            },
            Exchange {
                request_line: "DELETE /api/live-surfaces/surf-android-1",
                request: None,
                status: "200 OK",
                response: delete_json,
            },
            Exchange {
                request_line: "POST /api/sessions/sess-1/live-surfaces",
                request: Some(json!({
                    "kind": "android",
                    "targetId": "emulator-5554"
                })),
                status: "409 Conflict",
                response: conflict_json,
            },
        ])
        .await;

        let list = client.list_live_surfaces("sess-1").await.unwrap();
        assert_eq!(list.surfaces.len(), 1);
        assert!(list.mobile_single_surface_enforced);

        let created = client
            .create_live_surface(
                "sess-1",
                &CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("emulator-5554".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Pip),
                    max_fps: Some(15),
                    url: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(created.surface_id, "surf-android-1");

        let fetched = client.get_live_surface("surf-android-1").await.unwrap();
        assert_eq!(fetched.kind, LiveSurfaceKind::Android);

        let ticket = client
            .issue_live_surface_ticket("surf-android-1")
            .await
            .unwrap();
        assert!(ticket.has_dedicated_scope());
        assert!(ticket.can_control);

        let deleted = client.delete_live_surface("surf-android-1").await.unwrap();
        assert!(deleted.deleted);
        assert_eq!(deleted.surface_id, "surf-android-1");

        let err = client
            .create_live_surface(
                "sess-1",
                &CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("emulator-5554".to_owned()),
                    viewer_mode: None,
                    max_fps: None,
                    url: None,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(
            classify_live_surface_error(&err),
            LiveSurfaceApiErrorKind::InUse
        );

        assert!(client.list_live_surfaces("../bad").await.is_err());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn ws_stream_roundtrips_binary_frame_control_and_ignores_unknown_events() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = accept_async(tcp).await.unwrap();

            let hello = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let hello_val: Value = serde_json::from_str(&hello).unwrap();
            assert_eq!(hello_val["type"], "hello");
            assert_eq!(hello_val["surfaceId"], "surf-1");
            assert_eq!(hello_val["viewerMode"], "pip");

            let watch = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let watch_val: Value = serde_json::from_str(&watch).unwrap();
            assert_eq!(watch_val["type"], "watch");

            let ready = json!({
                "type": "ready",
                "surfaceId": "surf-1",
                "kind": "chrome",
                "state": "live",
                "generation": 1,
                "controlEpoch": 2,
                "controlOwner": "none",
                "canControl": true,
                "actions": {
                    "tap": true,
                    "swipe": true,
                    "unicodeText": true,
                    "home": false,
                    "back": true,
                    "enter": true
                },
                "maxInFlightFrames": 1
            });
            ws.send(Message::Text(ready.to_string().into()))
                .await
                .unwrap();
            ws.send(Message::Text(
                json!({ "type": "future.event" }).to_string().into(),
            ))
            .await
            .unwrap();

            let hdr = LiveSurfaceFrameHeader {
                version: LIVE_SURFACE_FRAME_VERSION,
                codec: LiveSurfaceFrameCodec::Png,
                rotation_deg: 0,
                generation: 1,
                frame_seq: 7,
                timestamp_ms: 42,
                width: 2,
                height: 2,
            };
            let mut packet = hdr.encode().unwrap().to_vec();
            packet.extend_from_slice(&[1, 2, 3, 4]);
            ws.send(Message::Binary(packet.into())).await.unwrap();

            let ack = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let ack_val: Value = serde_json::from_str(&ack).unwrap();
            assert_eq!(ack_val["type"], "frame.ack");
            assert_eq!(ack_val["frameSeq"], 7);
            let _ = ack_tx.send(());
        });

        let client = DeskClient::new(
            DeskConfig::new(format!("http://{addr}"), "live-surface-ws-token").unwrap(),
        )
        .unwrap();
        let ticket = LiveSurfaceTicketResponse {
            surface_id: "surf-1".to_owned(),
            ticket: "lst_ws_test_1234".to_owned(),
            ws_path: "/ws/live-surface?surfaceId=surf-1".to_owned(),
            expires_at: "2026-12-27T00:00:30Z".to_owned(),
            ttl_secs: 30,
            ticket_scope: LIVE_SURFACE_TICKET_SCOPE.to_owned(),
            can_control: true,
        };
        let (stream, mut rx) =
            LiveSurfaceStream::connect(&client, &ticket, LiveSurfaceViewerMode::Pip, 15)
                .await
                .unwrap();

        assert_eq!(rx.recv().await, Some(LiveSurfaceStreamEvent::Connected));
        match rx.recv().await.unwrap() {
            LiveSurfaceStreamEvent::ServerMessage(LiveSurfaceServerMessage::Ready(ev)) => {
                assert_eq!(ev.surface_id, "surf-1");
                assert_eq!(ev.control_epoch, 2);
            }
            other => panic!("expected ready event, got {other:?}"),
        }
        match rx.recv().await.unwrap() {
            LiveSurfaceStreamEvent::Frame { header, payload } => {
                assert_eq!(header.frame_seq, 7);
                assert_eq!(payload, vec![1, 2, 3, 4]);
                stream
                    .send_frame_ack(header.generation, header.frame_seq, None)
                    .unwrap();
            }
            other => panic!("expected frame event, got {other:?}"),
        }
        ack_rx.await.unwrap();
        stream.close();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn ws_stream_delivers_closed_event_when_server_disconnects() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = accept_async(tcp).await.unwrap();
            let _ = ws.next().await;
            let _ = ws.next().await;
            let _ = ws.close(None).await;
        });

        let client = DeskClient::new(
            DeskConfig::new(format!("http://{addr}"), "live-surface-close-token").unwrap(),
        )
        .unwrap();
        let ticket = LiveSurfaceTicketResponse {
            surface_id: "surf-1".to_owned(),
            ticket: "lst_close_test_1234".to_owned(),
            ws_path: "/ws/live-surface?surfaceId=surf-1".to_owned(),
            expires_at: "2026-12-27T00:00:30Z".to_owned(),
            ttl_secs: 30,
            ticket_scope: LIVE_SURFACE_TICKET_SCOPE.to_owned(),
            can_control: true,
        };
        let (stream, mut rx) =
            LiveSurfaceStream::connect(&client, &ticket, LiveSurfaceViewerMode::Pip, 15)
                .await
                .unwrap();
        assert_eq!(rx.recv().await, Some(LiveSurfaceStreamEvent::Connected));
        assert!(matches!(
            rx.recv().await,
            Some(LiveSurfaceStreamEvent::Closed { .. })
        ));
        drop(stream);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn ws_stream_accumulates_scroll_deltas_and_flushes_before_tap() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = accept_async(tcp).await.unwrap();
            let _ = ws.next().await;
            let _ = ws.next().await;

            let first = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let first_val: Value = serde_json::from_str(&first).unwrap();
            assert_eq!(first_val["type"], "input");
            assert_eq!(first_val["action"]["kind"], "scroll");
            assert_eq!(first_val["action"]["deltaX"], 15.0);
            assert_eq!(first_val["action"]["deltaY"], 30.0);

            let second = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let second_val: Value = serde_json::from_str(&second).unwrap();
            assert_eq!(second_val["type"], "input");
            assert_eq!(second_val["action"]["kind"], "tap");
            let _ = done_tx.send(());
        });

        let client = DeskClient::new(
            DeskConfig::new(format!("http://{addr}"), "live-surface-scroll-token").unwrap(),
        )
        .unwrap();
        let ticket = LiveSurfaceTicketResponse {
            surface_id: "surf-1".to_owned(),
            ticket: "lst_scroll_test_1234".to_owned(),
            ws_path: "/ws/live-surface?surfaceId=surf-1".to_owned(),
            expires_at: "2026-12-27T00:00:30Z".to_owned(),
            ttl_secs: 30,
            ticket_scope: LIVE_SURFACE_TICKET_SCOPE.to_owned(),
            can_control: true,
        };
        let (stream, _rx) =
            LiveSurfaceStream::connect(&client, &ticket, LiveSurfaceViewerMode::Expanded, 15)
                .await
                .unwrap();

        stream
            .send_input(ControlInput {
                input_id: "s-1".to_owned(),
                control_epoch: Some(1),
                is_composing: Some(false),
                action: LiveSurfaceInputAction::Scroll {
                    point: LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                    delta_x: 10.0,
                    delta_y: 12.0,
                },
            })
            .unwrap();
        stream
            .send_input(ControlInput {
                input_id: "s-2".to_owned(),
                control_epoch: Some(1),
                is_composing: Some(false),
                action: LiveSurfaceInputAction::Scroll {
                    point: LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                    delta_x: 5.0,
                    delta_y: 18.0,
                },
            })
            .unwrap();
        stream
            .send_input(ControlInput {
                input_id: "t-1".to_owned(),
                control_epoch: Some(1),
                is_composing: Some(false),
                action: LiveSurfaceInputAction::Tap {
                    point: LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                },
            })
            .unwrap();

        done_rx.await.unwrap();
        stream.close();
        server.await.unwrap();
    }
}
