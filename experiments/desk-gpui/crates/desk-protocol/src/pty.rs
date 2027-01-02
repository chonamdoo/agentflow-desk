use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use url::form_urlencoded;

use crate::client::DeskClient;
use crate::error::DeskError;

const PTY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PTY_EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Control frame prefix defined in `@codeden/contracts` `TERMINAL_CONTROL_PREFIX`.
pub const TERMINAL_CONTROL_PREFIX: char = '\u{0000}';

/// Control frames sent from `/ws/pty` prefixed with `\u0000`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PtyControlFrame {
    Opened {
        #[serde(rename = "ptyId")]
        pty_id: String,
        pid: u32,
        attached: bool,
    },
    Exited {
        #[serde(rename = "ptyId")]
        pty_id: String,
        #[serde(rename = "exitCode")]
        exit_code: Option<i32>,
    },
    Error {
        message: String,
    },
    #[serde(rename = "pty.ready")]
    Ready {
        #[serde(default)]
        cols: Option<u16>,
        #[serde(default)]
        rows: Option<u16>,
        #[serde(default, rename = "accountId")]
        account_id: Option<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
}

/// Client-to-server commands sent on `/ws/pty`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PtyClientCommand {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
    Kill,
}

/// Origin of a terminal UTF-8 output chunk relative to attach replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputOrigin {
    Scrollback,
    Live,
}

/// Parsed `/ws/pty` frame before scrollback/live boundary annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedPtyFrame {
    Control(PtyControlFrame),
    Output(String),
}

/// Events emitted by an attached [`PtyClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    Opened {
        pty_id: String,
        pid: u32,
        attached: bool,
    },
    Output {
        data: String,
        origin: OutputOrigin,
    },
    ScrollbackBoundary {
        scrollback_bytes: usize,
    },
    Exited {
        pty_id: String,
        exit_code: Option<i32>,
    },
    Error {
        message: String,
    },
    Ready {
        cols: Option<u16>,
        rows: Option<u16>,
        account_id: Option<String>,
        env: BTreeMap<String, String>,
    },
    Closed,
}

/// Tracks the transition from initial replayed scrollback to live PTY output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollbackTracker {
    attached: bool,
    boundary_crossed: bool,
    scrollback_bytes: usize,
    live_bytes: usize,
}

impl ScrollbackTracker {
    /// Creates a tracker for an opened PTY session (`attached = true` expects optional scrollback).
    pub fn new(attached: bool) -> Self {
        Self {
            attached,
            boundary_crossed: !attached,
            scrollback_bytes: 0,
            live_bytes: 0,
        }
    }

    /// Returns whether the stream has transitioned into live output.
    pub fn is_live(&self) -> bool {
        self.boundary_crossed
    }

    /// Total scrollback bytes observed during attach replay.
    pub fn scrollback_bytes(&self) -> usize {
        self.scrollback_bytes
    }

    /// Total live output bytes observed after the scrollback boundary.
    pub fn live_bytes(&self) -> usize {
        self.live_bytes
    }

    /// Classifies an incoming UTF-8 output chunk and reports when the scrollback boundary closes.
    pub fn record_output(&mut self, data: &str) -> (OutputOrigin, Option<usize>) {
        if self.boundary_crossed {
            self.live_bytes += data.len();
            return (OutputOrigin::Live, None);
        }

        // TerminalBridge emits the entire scrollback snapshot as the first frame after `opened`.
        self.scrollback_bytes += data.len();
        self.boundary_crossed = true;
        (OutputOrigin::Scrollback, Some(self.scrollback_bytes))
    }

    /// Marks the boundary crossed (for example when client input or exit occurs before any replay).
    pub fn mark_live(&mut self) -> Option<usize> {
        if !self.attached || self.boundary_crossed {
            return None;
        }
        self.boundary_crossed = true;
        Some(self.scrollback_bytes)
    }
}

/// Parses a `/ws/pty` text frame, separating `\u0000`-prefixed JSON control frames and `pty.ready` frames from UTF-8 output.
pub fn parse_pty_text_frame(frame: &str) -> Result<ParsedPtyFrame, DeskError> {
    if let Some(json_payload) = frame.strip_prefix(TERMINAL_CONTROL_PREFIX) {
        let control: PtyControlFrame = serde_json::from_str(json_payload)?;
        return Ok(ParsedPtyFrame::Control(control));
    }
    if frame.trim_start().starts_with('{')
        && let Ok(ctrl @ PtyControlFrame::Ready { .. }) =
            serde_json::from_str::<PtyControlFrame>(frame)
    {
        return Ok(ParsedPtyFrame::Control(ctrl));
    }
    Ok(ParsedPtyFrame::Output(frame.to_string()))
}

enum OutboundAction {
    Input(String),
    Resize { cols: u16, rows: u16 },
    Kill,
    Detach,
}

/// Metadata obtained when attaching to an existing runner PTY.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedPtyInfo {
    pub pty_id: String,
    pub pid: u32,
    pub attached: bool,
}

/// WebSocket terminal client for `/ws/pty`.
///
/// Dropping or detaching closes only the WebSocket connection; it never sends `kill`.
#[derive(Debug)]
pub struct PtyClient {
    info: AttachedPtyInfo,
    cmd_tx: mpsc::UnboundedSender<OutboundAction>,
    task: Option<tokio::task::JoinHandle<()>>,
}

enum OpenMode<'a> {
    AttachExisting(&'a str),
    OpenNew { session_id: Option<&'a str> },
}

#[derive(Debug, Clone)]
struct PendingPtyReady {
    cols: Option<u16>,
    rows: Option<u16>,
    account_id: Option<String>,
    env: BTreeMap<String, String>,
}

/// Builds a validated `/ws/pty?...` request path including optional `provider` and `accountId` query parameters.
pub fn build_pty_ws_path(
    pty_id: Option<&str>,
    session_id: Option<&str>,
    cols: u16,
    rows: u16,
    provider: Option<&str>,
    account_id: Option<&str>,
) -> Result<String, DeskError> {
    validate_dimensions(cols, rows)?;
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    if let Some(pid) = pty_id {
        validate_pty_id(pid)?;
        serializer.append_pair("ptyId", pid);
    } else if let Some(sid) = session_id {
        if sid.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        serializer.append_pair("sessionId", sid);
    }
    if let Some(prov) = provider.map(str::trim).filter(|s| !s.is_empty()) {
        if prov.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "provider must not contain NUL bytes".to_string(),
            ));
        }
        serializer.append_pair("provider", prov);
    }
    if let Some(aid) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        if aid.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "account_id must not contain NUL bytes".to_string(),
            ));
        }
        serializer.append_pair("accountId", aid);
    }
    serializer.append_pair("cols", &cols.to_string());
    serializer.append_pair("rows", &rows.to_string());
    Ok(format!("/ws/pty?{}", serializer.finish()))
}

impl PtyClient {
    /// Attaches strictly to an existing runner PTY (`ptyId` is required and never omitted).
    ///
    /// On connection failure, server error frame, or unexpected `attached: false`, returns an
    /// explicit [`DeskError::PtyAttachFailed`] and never opens a new PTY.
    pub async fn attach_existing(
        client: &DeskClient,
        pty_id: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        Self::attach_existing_with_options(client, pty_id, cols, rows, None, None).await
    }

    /// Attaches strictly to an existing runner PTY, forwarding optional `provider` and `accountId` hints.
    pub async fn attach_existing_with_options(
        client: &DeskClient,
        pty_id: &str,
        cols: u16,
        rows: u16,
        provider: Option<&str>,
        account_id: Option<&str>,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        Self::connect_with_timeout(
            client,
            OpenMode::AttachExisting(pty_id),
            cols,
            rows,
            provider,
            account_id,
            PTY_CONNECT_TIMEOUT,
        )
        .await
    }

    #[doc(hidden)]
    pub async fn attach_existing_with_timeout(
        client: &DeskClient,
        pty_id: &str,
        cols: u16,
        rows: u16,
        timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        Self::connect_with_timeout(
            client,
            OpenMode::AttachExisting(pty_id),
            cols,
            rows,
            None,
            None,
            timeout,
        )
        .await
    }

    /// Explicitly opens a brand-new runner PTY (ONLY for user-initiated "+ New Terminal").
    pub async fn open_new(
        client: &DeskClient,
        session_id: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        Self::open_new_with_options(client, session_id, None, None, cols, rows).await
    }

    /// Explicitly opens a brand-new runner PTY, forwarding optional `provider` and `accountId` hints.
    pub async fn open_new_with_options(
        client: &DeskClient,
        session_id: Option<&str>,
        provider: Option<&str>,
        account_id: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        Self::connect_with_timeout(
            client,
            OpenMode::OpenNew { session_id },
            cols,
            rows,
            provider,
            account_id,
            PTY_CONNECT_TIMEOUT,
        )
        .await
    }

    async fn connect_with_timeout(
        client: &DeskClient,
        mode: OpenMode<'_>,
        cols: u16,
        rows: u16,
        provider: Option<&str>,
        account_id: Option<&str>,
        connect_timeout: Duration,
    ) -> Result<(Self, mpsc::Receiver<PtyEvent>), DeskError> {
        let (expected_pty_id, session_id) = match mode {
            OpenMode::AttachExisting(pty_id) => (Some(pty_id), None),
            OpenMode::OpenNew { session_id } => (None, session_id),
        };
        let path = build_pty_ws_path(
            expected_pty_id,
            session_id,
            cols,
            rows,
            provider,
            account_id,
        )?;

        let err_id = expected_pty_id.unwrap_or("new");
        let request = client
            .build_ws_request(&path)
            .map_err(|err| DeskError::PtyAttachFailed {
                pty_id: err_id.to_string(),
                message: err.to_string(),
            })?;

        let (mut write, mut read, info, early_ready) =
            tokio::time::timeout(connect_timeout, async {
                let (ws_stream, _) =
                    connect_async(request)
                        .await
                        .map_err(|err| DeskError::PtyAttachFailed {
                            pty_id: err_id.to_string(),
                            message: err.to_string(),
                        })?;
                let (write, mut read) = ws_stream.split();
                let (info, early_ready) = read_opened(expected_pty_id, &mut read).await?;
                Ok::<_, DeskError>((write, read, info, early_ready))
            })
            .await
            .map_err(|_| DeskError::PtyAttachFailed {
                pty_id: err_id.to_string(),
                message: format!(
                    "timed out after {}ms waiting for PTY attach",
                    connect_timeout.as_millis()
                ),
            })??;

        let (event_tx, event_rx) = mpsc::channel(PTY_EVENT_CHANNEL_CAPACITY);
        let _ = event_tx
            .send(PtyEvent::Opened {
                pty_id: info.pty_id.clone(),
                pid: info.pid,
                attached: info.attached,
            })
            .await;
        if let Some(ready) = early_ready {
            let _ = event_tx
                .send(PtyEvent::Ready {
                    cols: ready.cols,
                    rows: ready.rows,
                    account_id: ready.account_id,
                    env: ready.env,
                })
                .await;
        }

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
        let mut tracker = ScrollbackTracker::new(info.attached);
        let strict_attach = expected_pty_id.is_some();
        let initial_pty_id = info.pty_id.clone();

        let task = tokio::spawn(async move {
            let mut utf8_tail = Vec::new();
            loop {
                tokio::select! {
                    biased;
                    action = cmd_rx.recv() => {
                        match action {
                            Some(OutboundAction::Input(data)) => {
                                if let Some(bytes) = tracker.mark_live()
                                    && event_tx
                                        .send(PtyEvent::ScrollbackBoundary {
                                            scrollback_bytes: bytes,
                                        })
                                        .await
                                        .is_err()
                                {
                                    break;
                                }
                                let msg = PtyClientCommand::Input { data };
                                if send_pty_command(&mut write, &msg).await.is_err() {
                                    break;
                                }
                            }
                            Some(OutboundAction::Resize { cols, rows }) => {
                                let msg = PtyClientCommand::Resize { cols, rows };
                                if send_pty_command(&mut write, &msg).await.is_err() {
                                    break;
                                }
                            }
                            Some(OutboundAction::Kill) => {
                                let _ = send_pty_command(&mut write, &PtyClientCommand::Kill).await;
                            }
                            Some(OutboundAction::Detach) | None => {
                                let _ = flush_utf8_tail(&mut utf8_tail, &mut tracker, &event_tx).await;
                                let _ = write.send(Message::Close(None)).await;
                                break;
                            }
                        }
                    }
                    incoming = read.next() => {
                        let Some(frame) = incoming else {
                            let _ = flush_utf8_tail(&mut utf8_tail, &mut tracker, &event_tx).await;
                            break;
                        };
                        match frame {
                            Ok(Message::Text(text)) => {
                                if !flush_utf8_tail(&mut utf8_tail, &mut tracker, &event_tx).await {
                                    break;
                                }
                                match parse_pty_text_frame(text.as_str()) {
                                    Ok(ParsedPtyFrame::Control(ctrl)) => {
                                        if !handle_control_frame(
                                            ctrl,
                                            &initial_pty_id,
                                            strict_attach,
                                            &mut tracker,
                                            &event_tx,
                                        )
                                        .await
                                        {
                                            break;
                                        }
                                    }
                                    Ok(ParsedPtyFrame::Output(data)) => {
                                        if !emit_pty_output(data, &mut tracker, &event_tx).await {
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        if event_tx
                                            .send(PtyEvent::Error {
                                                message: err.to_string(),
                                            })
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            Ok(Message::Binary(bytes)) => {
                                let text = decode_utf8_streaming(&mut utf8_tail, &bytes);
                                if !text.is_empty()
                                    && !emit_pty_output(text, &mut tracker, &event_tx).await
                                {
                                    break;
                                }
                            }
                            Ok(Message::Ping(payload)) => {
                                if write.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Message::Close(_)) => {
                                let _ = flush_utf8_tail(&mut utf8_tail, &mut tracker, &event_tx).await;
                                break;
                            }
                            Ok(_) => {}
                            Err(err) => {
                                let _ = flush_utf8_tail(&mut utf8_tail, &mut tracker, &event_tx).await;
                                let _ = event_tx
                                    .send(PtyEvent::Error {
                                        message: err.to_string(),
                                    })
                                    .await;
                                break;
                            }
                        }
                    }
                }
            }
            let _ = event_tx.send(PtyEvent::Closed).await;
        });

        Ok((
            Self {
                info,
                cmd_tx,
                task: Some(task),
            },
            event_rx,
        ))
    }

    /// Returns the attached PTY metadata (`ptyId`, `pid`, `attached`).
    pub fn info(&self) -> &AttachedPtyInfo {
        &self.info
    }

    /// Sends raw UTF-8 terminal input (`{"type":"input","data":...}`).
    pub fn send_input(&self, data: impl Into<String>) -> Result<(), DeskError> {
        self.cmd_tx
            .send(OutboundAction::Input(data.into()))
            .map_err(|_| DeskError::Transport("pty client is closed".to_string()))
    }

    /// Sends a terminal resize (`{"type":"resize","cols":...,"rows":...}`).
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), DeskError> {
        validate_dimensions(cols, rows)?;
        self.cmd_tx
            .send(OutboundAction::Resize { cols, rows })
            .map_err(|_| DeskError::Transport("pty client is closed".to_string()))
    }

    /// Explicitly kills the remote runner PTY process (`{"type":"kill"}`).
    ///
    /// Never invoked automatically on drop or detach.
    pub fn kill(&self) -> Result<(), DeskError> {
        self.cmd_tx
            .send(OutboundAction::Kill)
            .map_err(|_| DeskError::Transport("pty client is closed".to_string()))
    }

    /// Detaches by closing the WebSocket without killing the runner PTY.
    pub async fn detach(mut self) {
        let _ = self.cmd_tx.send(OutboundAction::Detach);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for PtyClient {
    fn drop(&mut self) {
        if self.task.is_some() {
            let _ = self.cmd_tx.send(OutboundAction::Detach);
        }
    }
}

async fn read_opened<R>(
    expected_pty_id: Option<&str>,
    read: &mut R,
) -> Result<(AttachedPtyInfo, Option<PendingPtyReady>), DeskError>
where
    R: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let err_pty_id = expected_pty_id.unwrap_or("new");
    let mut early_ready = None;
    while let Some(item) = read.next().await {
        let msg = item.map_err(|err| DeskError::PtyAttachFailed {
            pty_id: err_pty_id.to_string(),
            message: err.to_string(),
        })?;
        match msg {
            Message::Text(text) => match parse_pty_text_frame(text.as_str())? {
                ParsedPtyFrame::Control(PtyControlFrame::Opened {
                    pty_id,
                    pid,
                    attached,
                }) => {
                    if let Some(expected) = expected_pty_id {
                        if pty_id != expected {
                            return Err(DeskError::PtyAttachFailed {
                                pty_id: expected.to_string(),
                                message: format!(
                                    "server returned unexpected ptyId '{pty_id}' during attach"
                                ),
                            });
                        }
                        if !attached {
                            return Err(DeskError::PtyAttachFailed {
                                pty_id: expected.to_string(),
                                message: "server spawned a new PTY instead of attaching"
                                    .to_string(),
                            });
                        }
                    } else if pty_id.trim().is_empty() {
                        return Err(DeskError::PtyAttachFailed {
                            pty_id: err_pty_id.to_string(),
                            message: "server returned empty ptyId".to_string(),
                        });
                    }
                    return Ok((
                        AttachedPtyInfo {
                            pty_id,
                            pid,
                            attached,
                        },
                        early_ready,
                    ));
                }
                ParsedPtyFrame::Control(PtyControlFrame::Ready {
                    cols,
                    rows,
                    account_id,
                    env,
                }) => {
                    early_ready = Some(PendingPtyReady {
                        cols,
                        rows,
                        account_id,
                        env,
                    });
                }
                ParsedPtyFrame::Control(PtyControlFrame::Error { message }) => {
                    return Err(DeskError::PtyAttachFailed {
                        pty_id: err_pty_id.to_string(),
                        message,
                    });
                }
                ParsedPtyFrame::Control(PtyControlFrame::Exited { exit_code, .. }) => {
                    return Err(DeskError::PtyAttachFailed {
                        pty_id: err_pty_id.to_string(),
                        message: format!("pty exited before opened ({exit_code:?})"),
                    });
                }
                ParsedPtyFrame::Output(_) => {
                    return Err(DeskError::PtyAttachFailed {
                        pty_id: err_pty_id.to_string(),
                        message: "received terminal output before opened control frame".to_string(),
                    });
                }
            },
            Message::Close(frame) => {
                let reason = frame
                    .map(|f| f.reason.to_string())
                    .filter(|r| !r.is_empty())
                    .unwrap_or_else(|| "socket closed before opened frame".to_string());
                return Err(DeskError::PtyAttachFailed {
                    pty_id: err_pty_id.to_string(),
                    message: reason,
                });
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => {
                return Err(DeskError::PtyAttachFailed {
                    pty_id: err_pty_id.to_string(),
                    message: "unexpected non-text frame before opened control frame".to_string(),
                });
            }
        }
    }

    Err(DeskError::PtyAttachFailed {
        pty_id: err_pty_id.to_string(),
        message: "connection closed before opened control frame".to_string(),
    })
}

async fn handle_control_frame(
    ctrl: PtyControlFrame,
    expected_pty_id: &str,
    strict_attach: bool,
    tracker: &mut ScrollbackTracker,
    event_tx: &mpsc::Sender<PtyEvent>,
) -> bool {
    match ctrl {
        PtyControlFrame::Opened {
            pty_id,
            pid,
            attached,
        } => {
            if pty_id != expected_pty_id || (strict_attach && !attached) {
                let _ = event_tx
                    .send(PtyEvent::Error {
                        message: format!(
                            "unexpected opened control frame (expected '{expected_pty_id}', got '{pty_id}', attached={attached})"
                        ),
                    })
                    .await;
                return false;
            }
            event_tx
                .send(PtyEvent::Opened {
                    pty_id,
                    pid,
                    attached,
                })
                .await
                .is_ok()
        }
        PtyControlFrame::Exited { pty_id, exit_code } => {
            if let Some(bytes) = tracker.mark_live()
                && event_tx
                    .send(PtyEvent::ScrollbackBoundary {
                        scrollback_bytes: bytes,
                    })
                    .await
                    .is_err()
            {
                return false;
            }
            event_tx
                .send(PtyEvent::Exited { pty_id, exit_code })
                .await
                .is_ok()
        }
        PtyControlFrame::Error { message } => {
            event_tx.send(PtyEvent::Error { message }).await.is_ok()
        }
        PtyControlFrame::Ready {
            cols,
            rows,
            account_id,
            env,
        } => event_tx
            .send(PtyEvent::Ready {
                cols,
                rows,
                account_id,
                env,
            })
            .await
            .is_ok(),
    }
}

async fn emit_pty_output(
    data: String,
    tracker: &mut ScrollbackTracker,
    event_tx: &mpsc::Sender<PtyEvent>,
) -> bool {
    let (origin, boundary) = tracker.record_output(&data);
    if event_tx
        .send(PtyEvent::Output { data, origin })
        .await
        .is_err()
    {
        return false;
    }
    if let Some(bytes) = boundary
        && event_tx
            .send(PtyEvent::ScrollbackBoundary {
                scrollback_bytes: bytes,
            })
            .await
            .is_err()
    {
        return false;
    }
    true
}

async fn flush_utf8_tail(
    pending: &mut Vec<u8>,
    tracker: &mut ScrollbackTracker,
    event_tx: &mpsc::Sender<PtyEvent>,
) -> bool {
    if pending.is_empty() {
        return true;
    }
    let flushed = String::from_utf8_lossy(pending).into_owned();
    pending.clear();
    emit_pty_output(flushed, tracker, event_tx).await
}

fn decode_utf8_streaming(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    if chunk.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let combined;
    let slice: &[u8] = if pending.is_empty() {
        chunk
    } else {
        pending.extend_from_slice(chunk);
        combined = std::mem::take(pending);
        &combined
    };

    let mut pos = 0;
    while pos < slice.len() {
        match std::str::from_utf8(&slice[pos..]) {
            Ok(valid) => {
                out.push_str(valid);
                pos = slice.len();
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0 {
                    let valid =
                        std::str::from_utf8(&slice[pos..pos + valid_up_to]).unwrap_or_default();
                    out.push_str(valid);
                    pos += valid_up_to;
                }
                match err.error_len() {
                    None => {
                        pending.extend_from_slice(&slice[pos..]);
                        break;
                    }
                    Some(invalid_len) => {
                        out.push('\u{FFFD}');
                        pos += invalid_len;
                    }
                }
            }
        }
    }
    out
}

async fn send_pty_command<S>(write: &mut S, cmd: &PtyClientCommand) -> Result<(), DeskError>
where
    S: futures_util::Sink<Message> + Unpin,
    S::Error: std::fmt::Display,
{
    let json = serde_json::to_string(cmd)?;
    write
        .send(Message::Text(json.into()))
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))
}

fn validate_pty_id(pty_id: &str) -> Result<(), DeskError> {
    if pty_id.is_empty() || pty_id.len() > 100 {
        return Err(DeskError::InvalidConfig(
            "pty_id must be 1..=100 characters".to_string(),
        ));
    }
    if pty_id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DeskError::InvalidConfig(
            "pty_id must not contain whitespace or control characters".to_string(),
        ));
    }
    Ok(())
}

fn validate_dimensions(cols: u16, rows: u16) -> Result<(), DeskError> {
    if !(1..=1000).contains(&cols) {
        return Err(DeskError::InvalidConfig(format!(
            "cols must be in 1..=1000, got {cols}"
        )));
    }
    if !(1..=500).contains(&rows) {
        return Err(DeskError::InvalidConfig(format!(
            "rows must be in 1..=500, got {rows}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::decode_utf8_streaming;

    #[test]
    fn decode_utf8_streaming_preserves_split_korean_multibyte_chars() {
        let sample = "안녕 한글\n".as_bytes();
        let mut pending = Vec::new();
        let mut reconstructed = String::new();

        for byte in sample {
            reconstructed.push_str(&decode_utf8_streaming(
                &mut pending,
                std::slice::from_ref(byte),
            ));
        }

        assert!(pending.is_empty());
        assert_eq!(reconstructed, "안녕 한글\n");
        assert!(!reconstructed.contains('\u{FFFD}'));
    }

    #[test]
    fn decode_utf8_streaming_replaces_only_invalid_bytes_and_keeps_tail() {
        let mut pending = Vec::new();
        let first = decode_utf8_streaming(&mut pending, &[0xFF, 0xED, 0x95]);
        assert_eq!(first, "\u{FFFD}");
        assert_eq!(pending, vec![0xED, 0x95]);

        let second = decode_utf8_streaming(&mut pending, &[0x9C, b'!']);
        assert_eq!(second, "한!");
        assert!(pending.is_empty());
    }

    #[test]
    fn pty_ready_frame_and_ws_path_preserve_optional_agy_account_and_env() {
        let path = super::build_pty_ws_path(
            None,
            Some("sess-agy"),
            100,
            32,
            Some("agy"),
            Some("acct-agy-work"),
        )
        .unwrap();
        assert!(path.starts_with("/ws/pty?"));
        assert!(path.contains("sessionId=sess-agy"));
        assert!(path.contains("provider=agy"));
        assert!(path.contains("accountId=acct-agy-work"));

        let legacy_ready =
            super::parse_pty_text_frame(r#"{"type":"pty.ready","cols":80,"rows":24}"#).unwrap();
        assert_eq!(
            legacy_ready,
            super::ParsedPtyFrame::Control(super::PtyControlFrame::Ready {
                cols: Some(80),
                rows: Some(24),
                account_id: None,
                env: super::BTreeMap::new(),
            })
        );

        let agy_ready = super::parse_pty_text_frame(
            "\u{0000}{\"type\":\"pty.ready\",\"cols\":120,\"rows\":40,\"accountId\":\"acct-agy-work\",\"env\":{\"AGY_HOME\":\"/tmp/agy-work\"}}",
        )
        .unwrap();
        match agy_ready {
            super::ParsedPtyFrame::Control(super::PtyControlFrame::Ready {
                cols,
                rows,
                account_id,
                env,
            }) => {
                assert_eq!(cols, Some(120));
                assert_eq!(rows, Some(40));
                assert_eq!(account_id.as_deref(), Some("acct-agy-work"));
                assert_eq!(
                    env.get("AGY_HOME").map(String::as_str),
                    Some("/tmp/agy-work")
                );
            }
            other => panic!("expected Ready control frame, got {other:?}"),
        }
    }
}
