use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use url::form_urlencoded;

use crate::client::DeskClient;
use crate::error::DeskError;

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

/// Parses a `/ws/pty` text frame, separating `\u0000`-prefixed JSON control frames from UTF-8 output.
pub fn parse_pty_text_frame(frame: &str) -> Result<ParsedPtyFrame, DeskError> {
    if let Some(json_payload) = frame.strip_prefix(TERMINAL_CONTROL_PREFIX) {
        let control: PtyControlFrame = serde_json::from_str(json_payload)?;
        return Ok(ParsedPtyFrame::Control(control));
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
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

enum OpenMode<'a> {
    AttachExisting(&'a str),
    OpenNew { session_id: Option<&'a str> },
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
    ) -> Result<(Self, mpsc::UnboundedReceiver<PtyEvent>), DeskError> {
        Self::connect(client, OpenMode::AttachExisting(pty_id), cols, rows).await
    }

    /// Explicitly opens a brand-new runner PTY (ONLY for user-initiated "+ New Terminal").
    pub async fn open_new(
        client: &DeskClient,
        session_id: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PtyEvent>), DeskError> {
        Self::connect(client, OpenMode::OpenNew { session_id }, cols, rows).await
    }

    async fn connect(
        client: &DeskClient,
        mode: OpenMode<'_>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PtyEvent>), DeskError> {
        validate_dimensions(cols, rows)?;

        let (expected_pty_id, query) = {
            let mut serializer = form_urlencoded::Serializer::new(String::new());
            let expected = match mode {
                OpenMode::AttachExisting(pty_id) => {
                    validate_pty_id(pty_id)?;
                    serializer.append_pair("ptyId", pty_id);
                    Some(pty_id)
                }
                OpenMode::OpenNew { session_id } => {
                    if let Some(sid) = session_id {
                        if sid.trim().is_empty() {
                            return Err(DeskError::InvalidConfig(
                                "session_id must not be empty".to_string(),
                            ));
                        }
                        serializer.append_pair("sessionId", sid);
                    }
                    None
                }
            };
            serializer.append_pair("cols", &cols.to_string());
            serializer.append_pair("rows", &rows.to_string());
            (expected, serializer.finish())
        };
        let path = format!("/ws/pty?{query}");

        let err_id = expected_pty_id.unwrap_or("new");
        let request = client.build_ws_request(&path).map_err(|err| {
            DeskError::PtyAttachFailed {
                pty_id: err_id.to_string(),
                message: err.to_string(),
            }
        })?;

        let (ws_stream, _) = connect_async(request)
            .await
            .map_err(|err| DeskError::PtyAttachFailed {
                pty_id: err_id.to_string(),
                message: err.to_string(),
            })?;

        let (mut write, mut read) = ws_stream.split();
        let info = read_opened(expected_pty_id, &mut read).await?;

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let _ = event_tx.send(PtyEvent::Opened {
            pty_id: info.pty_id.clone(),
            pid: info.pid,
            attached: info.attached,
        });

        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let mut tracker = ScrollbackTracker::new(info.attached);

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    action = cmd_rx.recv() => {
                        match action {
                            Some(OutboundAction::Input(data)) => {
                                if let Some(bytes) = tracker.mark_live() {
                                    let _ = event_tx.send(PtyEvent::ScrollbackBoundary {
                                        scrollback_bytes: bytes,
                                    });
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
                                let _ = write.send(Message::Close(None)).await;
                                break;
                            }
                        }
                    }
                    incoming = read.next() => {
                        let Some(frame) = incoming else {
                            break;
                        };
                        match frame {
                            Ok(Message::Text(text)) => {
                                match parse_pty_text_frame(text.as_str()) {
                                    Ok(ParsedPtyFrame::Control(ctrl)) => {
                                        handle_control_frame(ctrl, &mut tracker, &event_tx);
                                    }
                                    Ok(ParsedPtyFrame::Output(data)) => {
                                        let (origin, boundary) = tracker.record_output(&data);
                                        let _ = event_tx.send(PtyEvent::Output { data, origin });
                                        if let Some(bytes) = boundary {
                                            let _ = event_tx.send(PtyEvent::ScrollbackBoundary {
                                                scrollback_bytes: bytes,
                                            });
                                        }
                                    }
                                    Err(err) => {
                                        let _ = event_tx.send(PtyEvent::Error {
                                            message: err.to_string(),
                                        });
                                    }
                                }
                            }
                            Ok(Message::Binary(bytes)) => {
                                let text = String::from_utf8_lossy(&bytes).into_owned();
                                let (origin, boundary) = tracker.record_output(&text);
                                let _ = event_tx.send(PtyEvent::Output { data: text, origin });
                                if let Some(sb_bytes) = boundary {
                                    let _ = event_tx.send(PtyEvent::ScrollbackBoundary {
                                        scrollback_bytes: sb_bytes,
                                    });
                                }
                            }
                            Ok(Message::Ping(payload)) => {
                                if write.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Message::Close(_)) => break,
                            Ok(_) => {}
                            Err(err) => {
                                let _ = event_tx.send(PtyEvent::Error {
                                    message: err.to_string(),
                                });
                                break;
                            }
                        }
                    }
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            let _ = write.send(Message::Close(None)).await;
                            break;
                        }
                    }
                }
            }
            let _ = event_tx.send(PtyEvent::Closed);
        });

        Ok((
            Self {
                info,
                cmd_tx,
                shutdown_tx,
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
        let _ = self.shutdown_tx.send(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for PtyClient {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(OutboundAction::Detach);
        let _ = self.shutdown_tx.send(true);
    }
}

async fn read_opened<R>(
    expected_pty_id: Option<&str>,
    read: &mut R,
) -> Result<AttachedPtyInfo, DeskError>
where
    R: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let err_pty_id = expected_pty_id.unwrap_or("new");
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
                    return Ok(AttachedPtyInfo {
                        pty_id,
                        pid,
                        attached,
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

fn handle_control_frame(
    ctrl: PtyControlFrame,
    tracker: &mut ScrollbackTracker,
    event_tx: &mpsc::UnboundedSender<PtyEvent>,
) {
    match ctrl {
        PtyControlFrame::Opened {
            pty_id,
            pid,
            attached,
        } => {
            let _ = event_tx.send(PtyEvent::Opened {
                pty_id,
                pid,
                attached,
            });
        }
        PtyControlFrame::Exited { pty_id, exit_code } => {
            if let Some(bytes) = tracker.mark_live() {
                let _ = event_tx.send(PtyEvent::ScrollbackBoundary {
                    scrollback_bytes: bytes,
                });
            }
            let _ = event_tx.send(PtyEvent::Exited { pty_id, exit_code });
        }
        PtyControlFrame::Error { message } => {
            let _ = event_tx.send(PtyEvent::Error { message });
        }
    }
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
