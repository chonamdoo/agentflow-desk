pub(super) mod boxing;
pub(super) mod decision;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;

use crate::features::browser_core::public_read::{
    ExtractedFieldSchema, ExtractedFieldSpec, PublicReadAction, RawDomExtraction,
    matches_allowed_path,
};
use crate::features::browser_core::redaction::{RedactionBox, SensitiveInputField};
use crate::features::browser_core::sanitizer::canonicalize_http_origin;
use crate::qa_browser::policy::{PNG_MAGIC, decode_base64};

use super::{LiveBrowserError, LiveBrowserResult};

const CDP_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_DIALOG_TEXT: usize = 10_000;
const DEFAULT_VIEWPORT_W: u32 = 1280;
const DEFAULT_VIEWPORT_H: u32 = 800;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTabDto {
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrowserDialogDto {
    pub dialog_id: String,
    pub tab_id: String,
    #[serde(rename = "type")]
    pub dialog_type: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FrameMetadataDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<f64>,
    pub device_width: f64,
    pub device_height: f64,
    pub page_scale_factor: f64,
    pub offset_top: f64,
    pub scroll_offset_x: f64,
    pub scroll_offset_y: f64,
}

#[derive(Debug, Clone)]
pub struct ScreencastFrame {
    pub media_type: String,
    pub data: String,
    pub width: u32,
    pub height: u32,
    pub tab_id: Option<String>,
    pub metadata: FrameMetadataDto,
}

#[derive(Debug, Clone)]
pub enum CdpEvent {
    Frame(ScreencastFrame),
    Tabs(Vec<BrowserTabDto>),
    Dialogs {
        dialogs: Vec<BrowserDialogDto>,
        closed: Option<Value>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct AppliedViewport {
    pub width: u32,
    pub height: u32,
    pub device_scale_factor: f64,
}

impl Default for AppliedViewport {
    fn default() -> Self {
        Self {
            width: DEFAULT_VIEWPORT_W,
            height: DEFAULT_VIEWPORT_H,
            device_scale_factor: 1.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInspection {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub html: String,
    #[serde(default = "default_dpr")]
    pub dpr: f64,
    #[serde(default)]
    pub sensitive_fields: Vec<SensitiveInputField>,
    #[serde(default)]
    pub live_boxes: Vec<RedactionBox>,
}

fn default_dpr() -> f64 {
    1.0
}

#[derive(Clone)]
struct TabInternal {
    tab_id: String,
    target_id: String,
    session_id: String,
    url: String,
    title: String,
    active: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ReadOnlyGuardStats {
    pub blocked_mutating_count: u64,
    pub blocked_cross_origin_count: u64,
    pub blocked_path_count: u64,
    pub blocked_document_cross_origin: Option<String>,
    pub blocked_document_path: Option<String>,
    pub blocked_new_tab: Option<String>,
    pub last_document_status: Option<u16>,
}

struct ReadOnlyNetworkGuard {
    primary_target_id: String,
    main_frame_id: Option<String>,
    allowed_origin: String,
    allowed_path_patterns: Vec<String>,
    stats: ReadOnlyGuardStats,
}

struct SharedCdpState {
    decision_epoch: u64,
    tabs: Vec<TabInternal>,
    next_tab_num: u64,
    dialogs: BTreeMap<String, BrowserDialogDto>,
    viewport: AppliedViewport,
    screencast: Option<ActiveScreencast>,
    screencast_session: Option<String>,
    read_only_guard: Option<ReadOnlyNetworkGuard>,
}

#[derive(Clone, Copy)]
struct ActiveScreencast {
    quality: u32,
    max_width: u32,
    max_height: u32,
    every_nth_frame: u32,
}

struct CdpCommand {
    decision: Option<decision::KeyDecision>,
    method: &'static str,
    params: Value,
    session: Option<String>,
    reply: oneshot::Sender<LiveBrowserResult<Value>>,
}

struct FireAndForgetAck {
    session: String,
    frame_session_id: i64,
}

pub(crate) struct LiveCdpClient {
    video_sampling: Arc<Mutex<()>>,
    commands: mpsc::Sender<CdpCommand>,
    shared: Arc<Mutex<SharedCdpState>>,
    events: broadcast::Sender<CdpEvent>,
    task: JoinHandle<()>,
}

impl LiveCdpClient {
    pub(super) async fn connect(port: u16, path: &str) -> LiveBrowserResult<Self> {
        if port == 0 || !valid_browser_path(path) {
            return Err(LiveBrowserError::gateway(
                "Invalid browser debugging endpoint",
            ));
        }
        let endpoint = format!("ws://{}:{port}{path}", Ipv4Addr::LOCALHOST);
        let (socket, _) = tokio::time::timeout(CDP_TIMEOUT, connect_async(endpoint))
            .await
            .map_err(|_| LiveBrowserError::timeout("Browser debugging connection timed out"))?
            .map_err(|_| {
                LiveBrowserError::gateway("Could not connect to browser debugging endpoint")
            })?;
        let (commands, receiver) = mpsc::channel(32);
        let (ack_tx, ack_rx) = mpsc::channel(64);
        let (events, _) = broadcast::channel(64);
        let shared = Arc::new(Mutex::new(SharedCdpState {
            decision_epoch: 0,
            tabs: Vec::new(),
            next_tab_num: 1,
            dialogs: BTreeMap::new(),
            viewport: AppliedViewport::default(),
            screencast: None,
            screencast_session: None,
            read_only_guard: None,
        }));
        let task = tokio::spawn(
            CdpConnection {
                socket,
                shared: Arc::clone(&shared),
                events: events.clone(),
                ack_tx,
                sequence: 0,
            }
            .run(receiver, ack_rx),
        );
        let client = Self {
            video_sampling: Arc::new(Mutex::new(())),
            commands,
            shared,
            events,
            task,
        };
        client.attach_initial_page().await?;
        Ok(client)
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.events.subscribe()
    }

    async fn send(
        &self,
        method: &'static str,
        params: Value,
        session: Option<String>,
    ) -> LiveBrowserResult<Value> {
        if method.starts_with("Input.")
            || matches!(
                method,
                "Target.activateTarget"
                    | "Target.closeTarget"
                    | "Target.createTarget"
                    | "Page.navigate"
                    | "Page.navigateToHistoryEntry"
                    | "Page.reload"
                    | "Page.handleJavaScriptDialog"
                    | "Emulation.setDeviceMetricsOverride"
            )
        {
            self.shared.lock().await.decision_epoch += 1;
        }
        tokio::time::timeout(CDP_TIMEOUT, async {
            let (reply, response) = oneshot::channel();
            self.commands
                .send(CdpCommand {
                    decision: None,
                    method,
                    params,
                    session,
                    reply,
                })
                .await
                .map_err(|_| LiveBrowserError::gateway("Browser debugging connection closed"))?;
            response
                .await
                .map_err(|_| LiveBrowserError::gateway("Browser debugging connection closed"))?
        })
        .await
        .map_err(|_| LiveBrowserError::timeout("Browser command timed out"))?
    }

    async fn attach_initial_page(&self) -> LiveBrowserResult<()> {
        let targets = self.send("Target.getTargets", json!({}), None).await?;
        let target_id = targets["targetInfos"]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item["type"].as_str() == Some("page"))
            })
            .and_then(|item| item["targetId"].as_str())
            .ok_or_else(|| LiveBrowserError::gateway("Browser did not expose a page target"))?
            .to_string();
        self.attach_target_as_tab(target_id, "about:blank".to_string(), true)
            .await?;
        self.send("Target.setDiscoverTargets", json!({"discover": true}), None)
            .await?;
        Ok(())
    }

    async fn attach_target_as_tab(
        &self,
        target_id: String,
        initial_url: String,
        make_active: bool,
    ) -> LiveBrowserResult<BrowserTabDto> {
        let attached = self
            .send(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
                None,
            )
            .await?;
        let session_id = attached["sessionId"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing target sessionId"))?
            .to_string();
        for method in ["Page.enable", "Runtime.enable"] {
            self.send(method, json!({}), Some(session_id.clone()))
                .await?;
        }
        let vp = self.shared.lock().await.viewport;
        self.apply_viewport_to_session(&session_id, vp).await?;
        let dto = {
            let mut state = self.shared.lock().await;
            let tab_id = format!("t{}", state.next_tab_num);
            state.next_tab_num += 1;
            if make_active {
                for tab in &mut state.tabs {
                    tab.active = false;
                }
            }
            let record = TabInternal {
                tab_id: tab_id.clone(),
                target_id,
                session_id,
                url: initial_url.clone(),
                title: String::new(),
                active: make_active || state.tabs.is_empty(),
            };
            let out = to_tab_dto(&record);
            state.tabs.push(record);
            out
        };
        self.broadcast_tabs().await;
        Ok(dto)
    }

    async fn apply_viewport_to_session(
        &self,
        session_id: &str,
        vp: AppliedViewport,
    ) -> LiveBrowserResult<()> {
        self.send(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": vp.width,
                "height": vp.height,
                "deviceScaleFactor": vp.device_scale_factor,
                "mobile": false,
                "screenWidth": vp.width,
                "screenHeight": vp.height,
            }),
            Some(session_id.to_string()),
        )
        .await?;
        Ok(())
    }

    pub(super) async fn list_tabs(&self) -> Vec<BrowserTabDto> {
        self.shared
            .lock()
            .await
            .tabs
            .iter()
            .map(to_tab_dto)
            .collect()
    }

    pub(super) async fn list_dialogs(&self) -> Vec<BrowserDialogDto> {
        self.shared.lock().await.dialogs.values().cloned().collect()
    }

    pub(crate) async fn current_viewport(&self) -> AppliedViewport {
        self.shared.lock().await.viewport
    }

    async fn broadcast_tabs(&self) {
        let tabs = self.list_tabs().await;
        let _ = self.events.send(CdpEvent::Tabs(tabs));
    }

    async fn resolve_tab_session(
        &self,
        tab_id: Option<&str>,
    ) -> LiveBrowserResult<(String, String)> {
        let state = self.shared.lock().await;
        let tab = match tab_id {
            Some(id) => state.tabs.iter().find(|t| t.tab_id == id),
            None => state
                .tabs
                .iter()
                .find(|t| t.active)
                .or_else(|| state.tabs.first()),
        };
        tab.map(|t| (t.tab_id.clone(), t.session_id.clone()))
            .ok_or_else(|| LiveBrowserError::not_found("tab_not_found", "Browser tab not found"))
    }

    pub(super) async fn open_tab(&self, url: Option<&str>) -> LiveBrowserResult<BrowserTabDto> {
        let created = self
            .send("Target.createTarget", json!({ "url": "about:blank" }), None)
            .await?;
        let target_id = created["targetId"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing created targetId"))?
            .to_string();
        let dto = self
            .attach_target_as_tab(target_id, "about:blank".to_string(), true)
            .await?;
        if let Some(target_url) = url {
            let _ = self.navigate(Some(&dto.tab_id), target_url).await?;
        }
        self.sync_viewport_and_screencast(false).await;
        if url.is_some() {
            let tabs = self.list_tabs().await;
            if let Some(updated) = tabs.into_iter().find(|t| t.tab_id == dto.tab_id) {
                return Ok(updated);
            }
        }
        Ok(dto)
    }

    pub(super) async fn close_tab(&self, tab_id: &str) -> LiveBrowserResult<bool> {
        let (target_id, next_active_target_id, remaining_after) = {
            let mut state = self.shared.lock().await;
            let Some(pos) = state.tabs.iter().position(|t| t.tab_id == tab_id) else {
                return Err(LiveBrowserError::not_found(
                    "tab_not_found",
                    "Browser tab not found",
                ));
            };
            let removed = state.tabs.remove(pos);
            state.dialogs.retain(|_, d| d.tab_id != tab_id);
            let next_target = if removed.active && !state.tabs.is_empty() {
                let next_idx = pos.min(state.tabs.len() - 1);
                state.tabs[next_idx].active = true;
                Some(state.tabs[next_idx].target_id.clone())
            } else {
                state
                    .tabs
                    .iter()
                    .find(|t| t.active)
                    .map(|t| t.target_id.clone())
            };
            (removed.target_id, next_target, state.tabs.len())
        };
        let _ = self
            .send("Target.closeTarget", json!({ "targetId": target_id }), None)
            .await;
        if let Some(next_target) = next_active_target_id {
            let _ = self
                .send(
                    "Target.activateTarget",
                    json!({ "targetId": next_target }),
                    None,
                )
                .await;
        }
        self.broadcast_tabs().await;
        if remaining_after > 0 {
            self.sync_viewport_and_screencast(false).await;
        }
        Ok(remaining_after == 0)
    }

    pub(super) async fn activate_tab(&self, tab_id: &str) -> LiveBrowserResult<()> {
        let target_id = {
            let mut state = self.shared.lock().await;
            let Some(found) = state.tabs.iter().find(|t| t.tab_id == tab_id) else {
                return Err(LiveBrowserError::not_found(
                    "tab_not_found",
                    "Browser tab not found",
                ));
            };
            let target_id = found.target_id.clone();
            for tab in &mut state.tabs {
                tab.active = tab.tab_id == tab_id;
            }
            target_id
        };
        let _ = self
            .send(
                "Target.activateTarget",
                json!({ "targetId": target_id }),
                None,
            )
            .await;
        self.broadcast_tabs().await;
        self.sync_viewport_and_screencast(false).await;
        Ok(())
    }

    pub(crate) async fn navigate(
        &self,
        tab_id: Option<&str>,
        url: &str,
    ) -> LiveBrowserResult<(String, Option<i64>)> {
        let (resolved_tab_id, session_id) = self.resolve_tab_session(tab_id).await?;
        let nav = self
            .send(
                "Page.navigate",
                json!({ "url": url }),
                Some(session_id.clone()),
            )
            .await?;
        if let Some(err_text) = nav["errorText"].as_str() {
            return Err(LiveBrowserError::gateway(format!(
                "Navigation failed: {err_text}"
            )));
        }
        if nav["isDownload"].as_bool() == Some(true) {
            return Err(LiveBrowserError::gateway(
                "Navigation resulted in a download",
            ));
        }
        self.wait_ready_state(&session_id).await;
        let final_url = self
            .refresh_tab_metadata(&resolved_tab_id, &session_id)
            .await
            .unwrap_or_else(|_| url.to_string());
        Ok((final_url, Some(200)))
    }

    async fn wait_ready_state(&self, session_id: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        loop {
            let state = self
                .evaluate_in_session(session_id, "document.readyState")
                .await
                .ok()
                .and_then(|v| v.as_str().map(ToString::to_string));
            if matches!(state.as_deref(), Some("interactive" | "complete")) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn refresh_tab_metadata(
        &self,
        tab_id: &str,
        session_id: &str,
    ) -> LiveBrowserResult<String> {
        let value = self
            .evaluate_in_session(session_id, "({url: location.href, title: document.title})")
            .await?;
        let url = value["url"].as_str().unwrap_or("about:blank").to_string();
        let title = value["title"].as_str().unwrap_or("").to_string();
        {
            let mut state = self.shared.lock().await;
            if let Some(tab) = state.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                tab.url = url.clone();
                tab.title = title;
            }
        }
        self.broadcast_tabs().await;
        Ok(url)
    }

    pub(crate) async fn history(
        &self,
        tab_id: Option<&str>,
        action: &str,
    ) -> LiveBrowserResult<String> {
        let (resolved_tab_id, session_id) = self.resolve_tab_session(tab_id).await?;
        match action {
            "reload" => {
                self.send("Page.reload", json!({}), Some(session_id.clone()))
                    .await?;
                self.wait_ready_state(&session_id).await;
            }
            "back" | "forward" => {
                let hist = self
                    .send(
                        "Page.getNavigationHistory",
                        json!({}),
                        Some(session_id.clone()),
                    )
                    .await?;
                let idx = hist["currentIndex"].as_i64().unwrap_or(0);
                let entries = hist["entries"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                let next_idx = if action == "back" { idx - 1 } else { idx + 1 };
                if next_idx >= 0
                    && let Some(entry) = entries.get(next_idx as usize)
                    && let Some(entry_id) = entry["id"].as_i64()
                {
                    self.send(
                        "Page.navigateToHistoryEntry",
                        json!({ "entryId": entry_id }),
                        Some(session_id.clone()),
                    )
                    .await?;
                    self.wait_ready_state(&session_id).await;
                }
            }
            _ => {
                return Err(LiveBrowserError::bad_request(
                    "invalid_history_action",
                    "action must be back, forward, or reload",
                ));
            }
        }
        self.refresh_tab_metadata(&resolved_tab_id, &session_id)
            .await
    }

    pub(super) async fn set_viewport(
        &self,
        width: u32,
        height: u32,
        device_scale_factor: f64,
    ) -> LiveBrowserResult<AppliedViewport> {
        let vp = AppliedViewport {
            width: width.clamp(200, 7680),
            height: height.clamp(200, 4320),
            device_scale_factor: if device_scale_factor.is_finite() {
                device_scale_factor.clamp(0.25, 8.0)
            } else {
                1.0
            },
        };
        {
            let mut state = self.shared.lock().await;
            state.viewport = vp;
        }
        self.sync_viewport_and_screencast(true).await;
        Ok(vp)
    }

    async fn sync_viewport_and_screencast(&self, apply_to_all: bool) {
        let (vp, sessions, watching, sc_session) = {
            let mut state = self.shared.lock().await;
            let vp = state.viewport;
            let watching = state.screencast.is_some();
            let prev = state
                .screencast_session
                .take()
                .filter(|prev_sess| state.tabs.iter().any(|t| t.session_id == *prev_sess));
            let sessions = if apply_to_all {
                state
                    .tabs
                    .iter()
                    .map(|t| t.session_id.clone())
                    .collect::<Vec<_>>()
            } else {
                state
                    .tabs
                    .iter()
                    .find(|t| t.active)
                    .or_else(|| state.tabs.first())
                    .map(|t| vec![t.session_id.clone()])
                    .unwrap_or_default()
            };
            (vp, sessions, watching, prev)
        };
        if let Some(prev_session) = sc_session {
            let _ = self
                .send("Page.stopScreencast", json!({}), Some(prev_session))
                .await;
        }
        for session_id in &sessions {
            let _ = self.apply_viewport_to_session(session_id, vp).await;
        }
        if watching {
            if let Ok(mut frame) = self.capture_frame_png().await {
                if (frame.width, frame.height) != (vp.width, vp.height) {
                    for session_id in &sessions {
                        let _ = self.apply_viewport_to_session(session_id, vp).await;
                    }
                    if let Ok(retried) = self.capture_frame_png().await {
                        frame = retried;
                    }
                }
                let _ = self.events.send(CdpEvent::Frame(frame));
            }
            self.restart_active_screencast_if_watching().await;
        }
    }

    async fn restart_active_screencast_if_watching(&self) {
        let cfg = self.shared.lock().await.screencast;
        if let Some(cfg) = cfg {
            let _ = self
                .start_screencast(
                    cfg.quality,
                    cfg.max_width,
                    cfg.max_height,
                    cfg.every_nth_frame,
                )
                .await;
        }
    }

    pub(super) async fn start_screencast(
        &self,
        quality: u32,
        max_width: u32,
        max_height: u32,
        every_nth_frame: u32,
    ) -> LiveBrowserResult<()> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let (vp, prev_session) = {
            let mut state = self.shared.lock().await;
            let prev = state.screencast_session.replace(session_id.clone());
            state.screencast = Some(ActiveScreencast {
                quality,
                max_width,
                max_height,
                every_nth_frame,
            });
            (state.viewport, prev)
        };
        if let Some(prev_sess) = prev_session {
            let _ = self
                .send("Page.stopScreencast", json!({}), Some(prev_sess))
                .await;
        }
        let eff_max_width = max_width.max(vp.width);
        let eff_max_height = max_height.max(vp.height);
        let _ = self
            .send(
                "Page.startScreencast",
                json!({
                    "format": "jpeg",
                    "quality": quality.clamp(10, 100),
                    "maxWidth": eff_max_width.clamp(100, 7680),
                    "maxHeight": eff_max_height.clamp(100, 4320),
                    "everyNthFrame": every_nth_frame.max(1),
                }),
                Some(session_id),
            )
            .await?;
        Ok(())
    }

    pub(super) async fn is_screencast_active(&self) -> bool {
        let state = self.shared.lock().await;
        state.screencast.is_some() || state.screencast_session.is_some()
    }

    pub(super) async fn stop_screencast(&self) {
        let prev_session = {
            let mut state = self.shared.lock().await;
            state.screencast = None;
            state.screencast_session.take()
        };
        if let Some(session_id) = prev_session {
            let _ = self
                .send("Page.stopScreencast", json!({}), Some(session_id))
                .await;
        } else if let Ok((_, session_id)) = self.resolve_tab_session(None).await {
            let _ = self
                .send("Page.stopScreencast", json!({}), Some(session_id))
                .await;
        }
    }

    pub(super) async fn capture_frame_png(&self) -> LiveBrowserResult<ScreencastFrame> {
        let (tab_id, session_id) = self.resolve_tab_session(None).await?;
        let vp = self.current_viewport().await;
        let res = self
            .send(
                "Page.captureScreenshot",
                json!({ "format": "png" }),
                Some(session_id),
            )
            .await?;
        let data = res["data"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing screenshot data"))?
            .to_string();
        let bytes = decode_base64(&data)
            .filter(|raw| raw.starts_with(PNG_MAGIC))
            .ok_or_else(|| LiveBrowserError::gateway("Browser returned invalid PNG"))?;
        let (width, height) = read_png_dimensions(&bytes).unwrap_or((vp.width, vp.height));
        Ok(ScreencastFrame {
            media_type: "image/png".to_string(),
            data,
            width,
            height,
            tab_id: Some(tab_id),
            metadata: FrameMetadataDto {
                timestamp: None,
                device_width: f64::from(vp.width),
                device_height: f64::from(vp.height),
                page_scale_factor: vp.device_scale_factor,
                offset_top: 0.0,
                scroll_offset_x: 0.0,
                scroll_offset_y: 0.0,
            },
        })
    }

    pub(crate) async fn capture_raw_png_bytes(&self) -> LiveBrowserResult<Vec<u8>> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let res = self
            .send(
                "Page.captureScreenshot",
                json!({ "format": "png" }),
                Some(session_id),
            )
            .await?;
        let data = res["data"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing screenshot data"))?;
        decode_base64(data)
            .filter(|raw| raw.starts_with(PNG_MAGIC))
            .ok_or_else(|| LiveBrowserError::gateway("Browser returned invalid PNG"))
    }

    pub(crate) async fn capture_frame_jpeg(&self, quality: u8) -> LiveBrowserResult<Vec<u8>> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let res = self
            .send(
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": quality.clamp(10, 100) }),
                Some(session_id),
            )
            .await?;
        let data = res["data"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing screenshot data"))?;
        decode_base64(data)
            .filter(|raw| raw.len() >= 2 && raw[0] == 0xff && raw[1] == 0xd8)
            .ok_or_else(|| LiveBrowserError::gateway("Browser returned invalid JPEG"))
    }

    pub(crate) async fn dispatch_input(&self, input: &Value) -> LiveBrowserResult<()> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let vp = self.current_viewport().await;
        let kind = input
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| LiveBrowserError::bad_request("invalid_input", "Missing input type"))?;
        match kind {
            "mouse.move" | "mouse.down" | "mouse.up" | "mouse.wheel" => {
                let raw_x = input.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let raw_y = input.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let frame_w = input
                    .get("frameWidth")
                    .and_then(Value::as_f64)
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.width));
                let frame_h = input
                    .get("frameHeight")
                    .and_then(Value::as_f64)
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.height));
                let target_w = input
                    .get("viewportWidth")
                    .and_then(Value::as_f64)
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.width));
                let target_h = input
                    .get("viewportHeight")
                    .and_then(Value::as_f64)
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.height));
                let x = (raw_x / frame_w) * target_w;
                let y = (raw_y / frame_h) * target_h;
                let modifiers = input.get("modifiers").and_then(Value::as_u64).unwrap_or(0);
                let cdp_type = match kind {
                    "mouse.move" => "mouseMoved",
                    "mouse.down" => "mousePressed",
                    "mouse.up" => "mouseReleased",
                    _ => "mouseWheel",
                };
                let mut params = json!({
                    "type": cdp_type,
                    "x": x,
                    "y": y,
                    "modifiers": modifiers,
                });
                if kind == "mouse.wheel" {
                    params["deltaX"] =
                        json!(input.get("deltaX").and_then(Value::as_f64).unwrap_or(0.0));
                    params["deltaY"] =
                        json!(input.get("deltaY").and_then(Value::as_f64).unwrap_or(0.0));
                } else {
                    params["button"] = json!(
                        input
                            .get("button")
                            .and_then(Value::as_str)
                            .unwrap_or("none")
                    );
                    params["clickCount"] =
                        json!(input.get("clickCount").and_then(Value::as_u64).unwrap_or(1));
                }
                self.send("Input.dispatchMouseEvent", params, Some(session_id))
                    .await?;
            }
            "key.down" | "key.up" | "key.char" => {
                let key = input.get("key").and_then(Value::as_str).unwrap_or("");
                let code = input.get("code").and_then(Value::as_str).unwrap_or("");
                let text = input.get("text").and_then(Value::as_str);
                let modifiers = input.get("modifiers").and_then(Value::as_u64).unwrap_or(0);
                let cdp_type = match kind {
                    "key.down" => {
                        if text.is_some() {
                            "keyDown"
                        } else {
                            "rawKeyDown"
                        }
                    }
                    "key.up" => "keyUp",
                    _ => "char",
                };
                let mut params = json!({
                    "type": cdp_type,
                    "key": key,
                    "code": code,
                    "modifiers": modifiers,
                });
                if let Some(t) = text {
                    params["text"] = json!(t);
                }
                self.send("Input.dispatchKeyEvent", params, Some(session_id))
                    .await?;
            }
            "text.insert" => {
                let text = input.get("text").and_then(Value::as_str).unwrap_or("");
                self.send(
                    "Input.insertText",
                    json!({ "text": text }),
                    Some(session_id),
                )
                .await?;
            }
            _ => {
                return Err(LiveBrowserError::bad_request(
                    "invalid_input",
                    "Unsupported input type",
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn handle_dialog(
        &self,
        dialog_id: &str,
        accept: bool,
        prompt_text: Option<&str>,
    ) -> LiveBrowserResult<bool> {
        let dialog = {
            let state = self.shared.lock().await;
            state.dialogs.get(dialog_id).cloned()
        };
        let Some(dialog) = dialog else {
            return Ok(false);
        };
        let (_, session_id) = self.resolve_tab_session(Some(&dialog.tab_id)).await?;
        let mut params = json!({ "accept": accept });
        if let Some(text) = prompt_text {
            params["promptText"] = json!(text);
        }
        self.send("Page.handleJavaScriptDialog", params, Some(session_id))
            .await?;
        let (dialogs, closed) = {
            let mut state = self.shared.lock().await;
            let removed = state.dialogs.remove(dialog_id);
            let remaining = state.dialogs.values().cloned().collect::<Vec<_>>();
            let closed = removed.map(|d| {
                json!({
                    "dialogId": d.dialog_id,
                    "tabId": d.tab_id,
                    "type": d.dialog_type,
                    "message": d.message,
                    "defaultValue": d.default_value,
                    "by": "viewer",
                    "accepted": accept,
                })
            });
            (remaining, closed)
        };
        let _ = self.events.send(CdpEvent::Dialogs { dialogs, closed });
        Ok(true)
    }

    pub(super) async fn inspect_page(&self) -> LiveBrowserResult<PageInspection> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let script = r#"(() => {
            const url = location.href || "";
            const title = document.title || "";
            const text = (document.body && document.body.innerText) ? document.body.innerText.slice(0, 65536) : "";
            const html = document.documentElement ? document.documentElement.outerHTML.slice(0, 131072) : "";
            const dpr = Number(window.devicePixelRatio) > 0 ? Number(window.devicePixelRatio) : 1;
            const sensitiveFields = [];
            const liveBoxes = [];
            const controls = document.querySelectorAll("input, select, textarea");
            for (const el of controls) {
                const inputType = (el.type || el.getAttribute("type") || "").trim().toLowerCase();
                const autocompleteRaw = (el.autocomplete || el.getAttribute("autocomplete") || "").trim();
                const autocomplete = autocompleteRaw || null;
                const rect = el.getBoundingClientRect();
                const active = rect.width > 0 && rect.height > 0 && !el.disabled;
                sensitiveFields.push({
                    inputType,
                    autocomplete,
                    name: el.getAttribute("name") || null,
                    id: el.getAttribute("id") || null,
                    active,
                });
                const acTokens = autocompleteRaw ? autocompleteRaw.toLowerCase().split(/\s+/) : [];
                const sensitive = active && (
                    inputType === "password" ||
                    acTokens.some(t => t === "one-time-code" || t === "current-password" || t === "new-password" || t.startsWith("cc-"))
                );
                if (sensitive) {
                    liveBoxes.push({
                        x: Math.max(0, rect.left),
                        y: Math.max(0, rect.top),
                        width: rect.width,
                        height: rect.height,
                    });
                }
            }
            return { url, title, text, html, dpr, sensitiveFields, liveBoxes };
        })()"#;
        let value = self.evaluate_in_session(&session_id, script).await?;
        serde_json::from_value::<PageInspection>(value)
            .map_err(|_| LiveBrowserError::gateway("Invalid page inspection payload"))
    }

    pub(super) async fn extract_content(&self, mode: &str) -> LiveBrowserResult<String> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let script = match mode {
            "links" => {
                r#"(() => Array.from(document.querySelectorAll("a[href]")).slice(0, 200).map(a => `${(a.textContent || "").trim()} => ${a.href}`).join("\n"))()"#
            }
            "table" => {
                r#"(() => Array.from(document.querySelectorAll("table tr")).slice(0, 200).map(tr => Array.from(tr.querySelectorAll("th,td")).map(c => (c.textContent || "").trim()).join(" | ")).join("\n"))()"#
            }
            _ => {
                r#"(() => (document.body && document.body.innerText) ? document.body.innerText : "")()"#
            }
        };
        let value = self.evaluate_in_session(&session_id, script).await?;
        Ok(value.as_str().unwrap_or_default().to_string())
    }

    pub(super) async fn enable_read_only_guard(
        &self,
        allowed_origin: String,
        allowed_path_patterns: Vec<String>,
    ) -> LiveBrowserResult<()> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let primary_target_id = {
            let state = self.shared.lock().await;
            state
                .tabs
                .iter()
                .find(|t| t.session_id == session_id)
                .map(|t| t.target_id.clone())
                .unwrap_or_default()
        };
        let main_frame_id = self
            .send("Page.getFrameTree", json!({}), Some(session_id.clone()))
            .await
            .ok()
            .and_then(|v| {
                v["frameTree"]["frame"]["id"]
                    .as_str()
                    .map(ToString::to_string)
            });
        {
            let mut state = self.shared.lock().await;
            state.read_only_guard = Some(ReadOnlyNetworkGuard {
                primary_target_id,
                main_frame_id,
                allowed_origin,
                allowed_path_patterns,
                stats: ReadOnlyGuardStats::default(),
            });
        }
        let _ = self
            .send(
                "Browser.setDownloadBehavior",
                json!({ "behavior": "deny" }),
                None,
            )
            .await;
        if let Err(err) = self
            .send(
                "Target.setAutoAttach",
                json!({
                    "autoAttach": true,
                    "waitForDebuggerOnStart": true,
                    "flatten": true,
                }),
                None,
            )
            .await
        {
            self.shared.lock().await.read_only_guard = None;
            return Err(err);
        }
        if let Err(err) = self
            .send(
                "Target.setAutoAttach",
                json!({
                    "autoAttach": true,
                    "waitForDebuggerOnStart": true,
                    "flatten": true,
                }),
                Some(session_id.clone()),
            )
            .await
        {
            self.disable_read_only_guard().await;
            return Err(err);
        }
        if let Err(err) = self
            .send("Network.enable", json!({}), Some(session_id.clone()))
            .await
        {
            self.disable_read_only_guard().await;
            return Err(err);
        }
        if let Err(err) = self
            .send(
                "Fetch.enable",
                json!({ "patterns": [{ "urlPattern": "*" }] }),
                Some(session_id),
            )
            .await
        {
            self.disable_read_only_guard().await;
            return Err(err);
        }
        Ok(())
    }

    pub(super) async fn read_only_guard_stats(&self) -> ReadOnlyGuardStats {
        self.shared
            .lock()
            .await
            .read_only_guard
            .as_ref()
            .map(|g| g.stats.clone())
            .unwrap_or_default()
    }

    pub(super) async fn disable_read_only_guard(&self) {
        if let Ok((_, session_id)) = self.resolve_tab_session(None).await {
            let _ = self
                .send(
                    "Target.setAutoAttach",
                    json!({
                        "autoAttach": false,
                        "waitForDebuggerOnStart": false,
                        "flatten": true,
                    }),
                    Some(session_id.clone()),
                )
                .await;
            let _ = self
                .send("Fetch.disable", json!({}), Some(session_id.clone()))
                .await;
            let _ = self
                .send("Network.disable", json!({}), Some(session_id))
                .await;
        }
        let _ = self
            .send(
                "Target.setAutoAttach",
                json!({
                    "autoAttach": false,
                    "waitForDebuggerOnStart": false,
                    "flatten": true,
                }),
                None,
            )
            .await;
        self.shared.lock().await.read_only_guard = None;
    }

    pub(super) async fn stop_and_blank(&self) {
        if let Ok((_, session_id)) = self.resolve_tab_session(None).await {
            let _ = self
                .send("Page.stopLoading", json!({}), Some(session_id))
                .await;
        }
        let _ = self.navigate(None, "about:blank").await;
    }

    pub(super) async fn enforce_only_allowed_tabs(
        &self,
        allowed_origin: &str,
        allowed_path_patterns: &[String],
    ) -> LiveBrowserResult<Option<String>> {
        let primary_target_id = {
            let state = self.shared.lock().await;
            state
                .tabs
                .iter()
                .find(|t| t.active)
                .or_else(|| state.tabs.first())
                .map(|t| t.target_id.clone())
        };
        let targets = self.send("Target.getTargets", json!({}), None).await?;
        let mut disallowed_url = None;
        let mut closed_ids = Vec::new();
        if let Some(items) = targets["targetInfos"].as_array() {
            for info in items {
                if info["type"].as_str() != Some("page") {
                    continue;
                }
                let Some(target_id) = info["targetId"].as_str() else {
                    continue;
                };
                let url = info["url"].as_str().unwrap_or("about:blank");
                if primary_target_id.as_deref() == Some(target_id) {
                    continue;
                }
                let allowed = url == "about:blank"
                    || (canonicalize_http_origin(url)
                        .ok()
                        .is_some_and(|o| o == allowed_origin)
                        && url::Url::parse(url).ok().is_some_and(|u| {
                            matches_allowed_path(u.path(), allowed_path_patterns)
                        }));
                if !allowed && disallowed_url.is_none() {
                    disallowed_url = Some(url.to_string());
                }
                let _ = self
                    .send("Target.closeTarget", json!({ "targetId": target_id }), None)
                    .await;
                closed_ids.push(target_id.to_string());
            }
        }
        if !closed_ids.is_empty() {
            let mut state = self.shared.lock().await;
            state.tabs.retain(|t| !closed_ids.contains(&t.target_id));
        }
        Ok(disallowed_url)
    }

    pub(super) async fn extract_public_fields(
        &self,
        action: PublicReadAction,
        schema: &ExtractedFieldSchema,
        selected_fields: &[&ExtractedFieldSpec],
    ) -> LiveBrowserResult<RawDomExtraction> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let spec = json!({
            "action": action.as_str(),
            "containerSelector": schema.container_selector,
            "itemSelector": schema.item_selector,
            "emptyStateSelector": schema.empty_state_selector,
            "maxItems": schema.max_items,
            "fields": selected_fields.iter().map(|f| json!({
                "name": f.name,
                "selector": f.selector,
                "maxLen": f.max_len,
            })).collect::<Vec<_>>(),
        });
        let spec_json = serde_json::to_string(&spec)
            .map_err(|_| LiveBrowserError::gateway("Could not serialize extraction schema"))?;
        let script = format!(
            r#"(() => {{
                const cfg = {spec_json};
                const container = document.querySelector(cfg.containerSelector);
                if (!container) {{
                    return {{ containerFound: false, emptyStateFound: false, items: [] }};
                }}
                const emptyEl = cfg.emptyStateSelector ? container.querySelector(cfg.emptyStateSelector) : null;
                const readFields = (root) => {{
                    const out = {{}};
                    for (const f of cfg.fields) {{
                        const el = root.querySelector(f.selector);
                        if (!el) {{
                            out[f.name] = null;
                        }} else {{
                            const txt = (el.textContent || "").trim();
                            out[f.name] = txt.slice(0, f.maxLen * 4);
                        }}
                    }}
                    return out;
                }};
                const items = [];
                if (cfg.action === "list") {{
                    const nodes = Array.from(container.querySelectorAll(cfg.itemSelector)).slice(0, cfg.maxItems);
                    for (const node of nodes) {{
                        items.push(readFields(node));
                    }}
                }} else {{
                    items.push(readFields(container));
                }}
                return {{ containerFound: true, emptyStateFound: Boolean(emptyEl), items }};
            }})()"#
        );
        let value = self.evaluate_in_session(&session_id, &script).await?;
        serde_json::from_value::<RawDomExtraction>(value)
            .map_err(|_| LiveBrowserError::gateway("Invalid public field extraction payload"))
    }

    pub(super) async fn click_selector(&self, selector: &str) -> LiveBrowserResult<bool> {
        let (resolved_tab_id, session_id) = self.resolve_tab_session(None).await?;
        let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_string());
        let script = format!(
            r#"(() => {{
                const el = document.querySelector({sel_json});
                if (!el) return null;
                const r = el.getBoundingClientRect();
                if (r.width <= 0 || r.height <= 0) return null;
                const link = el.closest ? el.closest("a[href]") : null;
                return {{
                    x: r.left + r.width / 2,
                    y: r.top + r.height / 2,
                    beforeUrl: location.href || "",
                    expectedHref: link ? (link.href || null) : null
                }};
            }})()"#
        );
        let value = self.evaluate_in_session(&session_id, &script).await?;
        let Some(x) = value.get("x").and_then(Value::as_f64) else {
            return Ok(false);
        };
        let Some(y) = value.get("y").and_then(Value::as_f64) else {
            return Ok(false);
        };
        let before_url = value
            .get("beforeUrl")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let expects_nav = value
            .get("expectedHref")
            .and_then(Value::as_str)
            .is_some_and(|href| !href.is_empty() && href != before_url);
        for ev in ["mousePressed", "mouseReleased"] {
            self.send(
                "Input.dispatchMouseEvent",
                json!({
                    "type": ev,
                    "x": x,
                    "y": y,
                    "button": "left",
                    "clickCount": 1,
                }),
                Some(session_id.clone()),
            )
            .await?;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        if expects_nav {
            let nav_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while tokio::time::Instant::now() < nav_deadline {
                let current = self
                    .evaluate_in_session(&session_id, "location.href || ''")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(ToString::to_string));
                if current.as_deref().is_some_and(|u| u != before_url) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        self.wait_ready_state(&session_id).await;
        let _ = self
            .refresh_tab_metadata(&resolved_tab_id, &session_id)
            .await;
        Ok(true)
    }

    pub(super) async fn type_selector(
        &self,
        selector: &str,
        text: &str,
    ) -> LiveBrowserResult<bool> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".to_string());
        let script = format!(
            r#"(() => {{
                const el = document.querySelector({sel_json});
                if (!el) return false;
                const inputType = (el.type || el.getAttribute("type") || "").trim().toLowerCase();
                const acRaw = (el.autocomplete || el.getAttribute("autocomplete") || "").trim().toLowerCase();
                const acTokens = acRaw ? acRaw.split(/\s+/) : [];
                const isSensitive = inputType === "password" || acTokens.some(t =>
                    t === "one-time-code" ||
                    t === "current-password" ||
                    t === "new-password" ||
                    t.startsWith("cc-")
                );
                if (isSensitive) return "forbidden_sensitive";
                el.focus();
                return true;
            }})()"#
        );
        let value = self.evaluate_in_session(&session_id, &script).await?;
        if value.as_str() == Some("forbidden_sensitive") {
            return Err(LiveBrowserError::forbidden(
                "credential_fill_headless_forbidden",
                "Typing into password, OTP, or payment fields is disabled",
            ));
        }
        if value.as_bool() != Some(true) {
            return Ok(false);
        }
        self.send(
            "Input.insertText",
            json!({ "text": text }),
            Some(session_id),
        )
        .await?;
        Ok(true)
    }

    async fn evaluate_in_session(
        &self,
        session_id: &str,
        expression: &str,
    ) -> LiveBrowserResult<Value> {
        let tree = self
            .send("Page.getFrameTree", json!({}), Some(session_id.to_string()))
            .await?;
        let frame_id = tree["frameTree"]["frame"]["id"]
            .as_str()
            .ok_or_else(|| LiveBrowserError::gateway("Missing frame id"))?;
        let world = self
            .send(
                "Page.createIsolatedWorld",
                json!({ "frameId": frame_id, "worldName": "af-browser-live" }),
                Some(session_id.to_string()),
            )
            .await?;
        let context_id = world["executionContextId"]
            .as_i64()
            .ok_or_else(|| LiveBrowserError::gateway("Missing isolated world context"))?;
        let result = self
            .send(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "contextId": context_id,
                    "returnByValue": true,
                    "silent": true,
                }),
                Some(session_id.to_string()),
            )
            .await?;
        if result.get("exceptionDetails").is_some() {
            return Err(LiveBrowserError::gateway("Page evaluation failed"));
        }
        result["result"]
            .get("value")
            .cloned()
            .ok_or_else(|| LiveBrowserError::gateway("No page evaluation value"))
    }

    pub(super) async fn read_account_identity(
        &self,
        selector: &str,
    ) -> LiveBrowserResult<Option<String>> {
        let (_, session_id) = self.resolve_tab_session(None).await?;
        let sel_json = serde_json::to_string(selector)
            .map_err(|_| LiveBrowserError::gateway("Could not serialize account selector"))?;
        let script = format!(
            r#"(() => {{
                const el = document.querySelector({sel_json});
                if (!el) return null;
                const attr = el.getAttribute("data-account-id");
                const raw = (attr && attr.trim()) ? attr.trim() : (el.textContent || "").trim();
                return raw ? raw.slice(0, 128) : null;
            }})()"#
        );
        let value = self.evaluate_in_session(&session_id, &script).await?;
        Ok(value
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .map(ToString::to_string))
    }

    pub(super) async fn close_browser_gracefully(&self) {
        let _ = self.send("Browser.close", json!({}), None).await;
        self.close().await;
    }

    pub(super) async fn close(&self) {
        let _ = self.send("Browser.close", json!({}), None).await;
    }
}

impl Drop for LiveCdpClient {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct CdpConnection {
    socket: Socket,
    shared: Arc<Mutex<SharedCdpState>>,
    events: broadcast::Sender<CdpEvent>,
    ack_tx: mpsc::Sender<FireAndForgetAck>,
    sequence: u64,
}

impl CdpConnection {
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<CdpCommand>,
        mut acks: mpsc::Receiver<FireAndForgetAck>,
    ) {
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { return };
                    let result = self.execute(&command).await;
                    match result {
                        Ok(payload) => {
                            let res = payload
                                .get("result")
                                .cloned()
                                .ok_or_else(|| LiveBrowserError::gateway(format!("Browser command failed: {}", command.method)));
                            let _ = command.reply.send(res);
                        }
                        Err(err) if err.code == "stale_observation" => {
                            let _ = command.reply.send(Err(err));
                        }
                        Err(err) => {
                            let _ = command.reply.send(Err(err));
                            return;
                        }
                    }
                }
                ack = acks.recv() => {
                    let Some(ack) = ack else { continue };
                    self.sequence += 1;
                    let req = json!({
                        "id": self.sequence,
                        "method": "Page.screencastFrameAck",
                        "params": { "sessionId": ack.frame_session_id },
                        "sessionId": ack.session,
                    });
                    if self.socket.send(Message::Text(req.to_string().into())).await.is_err() {
                        return;
                    }
                }
                incoming = self.socket.next() => {
                    let Ok(value) = parse_ws_json(incoming) else { return };
                    self.handle_event(&value).await;
                }
            }
        }
    }

    async fn exchange(&mut self, command: &CdpCommand) -> LiveBrowserResult<Value> {
        self.sequence += 1;
        let id = self.sequence;
        let mut request = json!({
            "id": id,
            "method": command.method,
            "params": command.params,
        });
        if let Some(session) = &command.session {
            request["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::Text(request.to_string().into()))
            .await
            .map_err(|_| LiveBrowserError::gateway("Browser debugging connection closed"))?;
        loop {
            let value = parse_ws_json(self.socket.next().await)?;
            if value["id"].as_u64() == Some(id) {
                return Ok(value);
            }
            self.handle_event(&value).await;
        }
    }

    async fn handle_event(&mut self, value: &Value) {
        let Some(method) = value.get("method").and_then(Value::as_str) else {
            return;
        };
        let params = &value["params"];
        let event_session = value.get("sessionId").and_then(Value::as_str);
        if matches!(
            method,
            "Page.frameNavigated"
                | "Page.navigatedWithinDocument"
                | "Page.javascriptDialogOpening"
                | "Target.detachedFromTarget"
        ) {
            self.shared.lock().await.decision_epoch += 1;
        }
        match method {
            "Page.windowOpen" => {
                let open_url = params.get("url").and_then(Value::as_str).unwrap_or("");
                let mut state = self.shared.lock().await;
                if let Some(guard) = state.read_only_guard.as_mut() {
                    let allowed = open_url == "about:blank"
                        || (canonicalize_http_origin(open_url)
                            .ok()
                            .is_some_and(|o| o == guard.allowed_origin)
                            && url::Url::parse(open_url).ok().is_some_and(|u| {
                                matches_allowed_path(u.path(), &guard.allowed_path_patterns)
                            }));
                    if !allowed && guard.stats.blocked_new_tab.is_none() {
                        guard.stats.blocked_new_tab = Some(open_url.to_string());
                    }
                }
            }
            "Target.attachedToTarget" => {
                let Some(attached_session) = params.get("sessionId").and_then(Value::as_str) else {
                    return;
                };
                let info = &params["targetInfo"];
                let target_id = info["targetId"].as_str().unwrap_or("");
                let target_type = info["type"].as_str().unwrap_or("");
                let target_url = info["url"].as_str().unwrap_or("about:blank");
                let action = {
                    let mut state = self.shared.lock().await;
                    if let Some(guard) = state.read_only_guard.as_mut() {
                        if target_id == guard.primary_target_id {
                            None
                        } else if target_type == "page" {
                            if guard.stats.blocked_new_tab.is_none() {
                                guard.stats.blocked_new_tab = Some(target_url.to_string());
                            }
                            Some(false)
                        } else {
                            Some(true)
                        }
                    } else {
                        None
                    }
                };
                match action {
                    Some(false) => {
                        self.sequence += 1;
                        let close_cmd = json!({
                            "id": self.sequence,
                            "method": "Target.closeTarget",
                            "params": { "targetId": target_id },
                        });
                        let _ = self
                            .socket
                            .send(Message::Text(close_cmd.to_string().into()))
                            .await;
                    }
                    Some(true) => {
                        self.sequence += 1;
                        let fetch_cmd = json!({
                            "id": self.sequence,
                            "method": "Fetch.enable",
                            "params": { "patterns": [{ "urlPattern": "*" }] },
                            "sessionId": attached_session,
                        });
                        let _ = self
                            .socket
                            .send(Message::Text(fetch_cmd.to_string().into()))
                            .await;
                        self.sequence += 1;
                        let resume_cmd = json!({
                            "id": self.sequence,
                            "method": "Runtime.runIfWaitingForDebugger",
                            "params": {},
                            "sessionId": attached_session,
                        });
                        let _ = self
                            .socket
                            .send(Message::Text(resume_cmd.to_string().into()))
                            .await;
                    }
                    None => {}
                }
            }
            "Fetch.requestPaused" => {
                let Some(request_id) = params.get("requestId").and_then(Value::as_str) else {
                    return;
                };
                let Some(sess) = event_session else {
                    return;
                };
                let req_method = params["request"]["method"]
                    .as_str()
                    .map(str::to_ascii_uppercase);
                let req_url = params["request"]["url"].as_str().unwrap_or("");
                let resource_type = params["resourceType"].as_str().unwrap_or("");
                let frame_id = params.get("frameId").and_then(Value::as_str);
                let allow = {
                    let mut state = self.shared.lock().await;
                    if let Some(guard) = state.read_only_guard.as_mut() {
                        let is_main_frame = match (frame_id, guard.main_frame_id.as_deref()) {
                            (Some(f), Some(m)) => f == m,
                            _ => resource_type == "Document",
                        };
                        if !matches!(req_method.as_deref(), Some("GET" | "HEAD")) {
                            guard.stats.blocked_mutating_count += 1;
                            false
                        } else if req_url == "about:blank" {
                            true
                        } else {
                            let origin_ok = canonicalize_http_origin(req_url)
                                .ok()
                                .is_some_and(|o| o == guard.allowed_origin);
                            if !origin_ok {
                                guard.stats.blocked_cross_origin_count += 1;
                                if resource_type == "Document"
                                    && is_main_frame
                                    && guard.stats.blocked_document_cross_origin.is_none()
                                {
                                    guard.stats.blocked_document_cross_origin =
                                        Some(req_url.to_string());
                                }
                                false
                            } else if resource_type == "Document" && is_main_frame {
                                let path_ok = url::Url::parse(req_url).ok().is_some_and(|u| {
                                    matches_allowed_path(u.path(), &guard.allowed_path_patterns)
                                });
                                if !path_ok {
                                    guard.stats.blocked_path_count += 1;
                                    if guard.stats.blocked_document_path.is_none() {
                                        guard.stats.blocked_document_path =
                                            Some(req_url.to_string());
                                    }
                                    false
                                } else {
                                    true
                                }
                            } else {
                                true
                            }
                        }
                    } else {
                        true
                    }
                };
                self.sequence += 1;
                let reply = if allow {
                    json!({
                        "id": self.sequence,
                        "method": "Fetch.continueRequest",
                        "params": { "requestId": request_id },
                        "sessionId": sess,
                    })
                } else {
                    json!({
                        "id": self.sequence,
                        "method": "Fetch.failRequest",
                        "params": {
                            "requestId": request_id,
                            "errorReason": "BlockedByClient",
                        },
                        "sessionId": sess,
                    })
                };
                let _ = self
                    .socket
                    .send(Message::Text(reply.to_string().into()))
                    .await;
            }
            "Network.responseReceived" => {
                if params.get("type").and_then(Value::as_str) == Some("Document")
                    && let Some(status) = params["response"]["status"]
                        .as_u64()
                        .and_then(|s| u16::try_from(s).ok())
                {
                    let frame_id = params.get("frameId").and_then(Value::as_str);
                    let mut state = self.shared.lock().await;
                    if let Some(guard) = state.read_only_guard.as_mut() {
                        let is_main = match (frame_id, guard.main_frame_id.as_deref()) {
                            (Some(f), Some(m)) => f == m,
                            _ => true,
                        };
                        if is_main {
                            guard.stats.last_document_status = Some(status);
                        }
                    }
                }
            }
            "Page.screencastFrame" => {
                let Some(data) = params.get("data").and_then(Value::as_str) else {
                    return;
                };
                if let (Some(sess), Some(frame_sid)) = (
                    event_session,
                    params.get("sessionId").and_then(Value::as_i64),
                ) {
                    let _ = self.ack_tx.try_send(FireAndForgetAck {
                        session: sess.to_string(),
                        frame_session_id: frame_sid,
                    });
                }
                let meta = &params["metadata"];
                let (tab_id, vp) = {
                    let state = self.shared.lock().await;
                    let tid = event_session.and_then(|s| {
                        state
                            .tabs
                            .iter()
                            .find(|t| t.session_id == s)
                            .map(|t| t.tab_id.clone())
                    });
                    (tid, state.viewport)
                };
                let device_width = meta["deviceWidth"]
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.width));
                let device_height = meta["deviceHeight"]
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .unwrap_or(f64::from(vp.height));
                let frame = ScreencastFrame {
                    media_type: "image/jpeg".to_string(),
                    data: data.to_string(),
                    width: device_width.round().max(1.0) as u32,
                    height: device_height.round().max(1.0) as u32,
                    tab_id,
                    metadata: FrameMetadataDto {
                        timestamp: meta["timestamp"].as_f64(),
                        device_width,
                        device_height,
                        page_scale_factor: meta["pageScaleFactor"].as_f64().unwrap_or(1.0),
                        offset_top: meta["offsetTop"].as_f64().unwrap_or(0.0),
                        scroll_offset_x: meta["scrollOffsetX"].as_f64().unwrap_or(0.0),
                        scroll_offset_y: meta["scrollOffsetY"].as_f64().unwrap_or(0.0),
                    },
                };
                let _ = self.events.send(CdpEvent::Frame(frame));
            }
            "Target.targetInfoChanged" => {
                let info = &params["targetInfo"];
                let Some(target_id) = info["targetId"].as_str() else {
                    return;
                };
                let mut changed = false;
                let tabs = {
                    let mut state = self.shared.lock().await;
                    if let Some(tab) = state.tabs.iter_mut().find(|t| t.target_id == target_id) {
                        if let Some(url) = info["url"].as_str()
                            && tab.url != url
                        {
                            tab.url = url.to_string();
                            changed = true;
                        }
                        if let Some(title) = info["title"].as_str()
                            && tab.title != title
                        {
                            tab.title = title.to_string();
                            changed = true;
                        }
                    }
                    if changed {
                        Some(state.tabs.iter().map(to_tab_dto).collect::<Vec<_>>())
                    } else {
                        None
                    }
                };
                if let Some(tabs) = tabs {
                    let _ = self.events.send(CdpEvent::Tabs(tabs));
                }
            }
            "Page.javascriptDialogOpening" => {
                let Some(sess) = event_session else {
                    return;
                };
                let dialogs = {
                    let mut state = self.shared.lock().await;
                    let Some(tab_id) = state
                        .tabs
                        .iter()
                        .find(|t| t.session_id == sess)
                        .map(|t| t.tab_id.clone())
                    else {
                        return;
                    };
                    let dialog_id = format!("d{}", Uuid::new_v4().simple());
                    let raw_type = params["type"].as_str().unwrap_or("alert");
                    let dialog_type = match raw_type {
                        "alert" | "confirm" | "prompt" | "beforeunload" => raw_type,
                        _ => "alert",
                    }
                    .to_string();
                    let message =
                        truncate_chars(params["message"].as_str().unwrap_or(""), MAX_DIALOG_TEXT);
                    let default_value = params["defaultPrompt"]
                        .as_str()
                        .map(|s| truncate_chars(s, MAX_DIALOG_TEXT));
                    state.dialogs.retain(|_, d| d.tab_id != tab_id);
                    state.dialogs.insert(
                        dialog_id.clone(),
                        BrowserDialogDto {
                            dialog_id,
                            tab_id,
                            dialog_type,
                            message,
                            default_value,
                        },
                    );
                    state.dialogs.values().cloned().collect::<Vec<_>>()
                };
                let _ = self.events.send(CdpEvent::Dialogs {
                    dialogs,
                    closed: None,
                });
            }
            "Page.javascriptDialogClosed" => {
                let Some(sess) = event_session else {
                    return;
                };
                let accepted = params["result"].as_bool().unwrap_or(false);
                let out = {
                    let mut state = self.shared.lock().await;
                    let tab_id = state
                        .tabs
                        .iter()
                        .find(|t| t.session_id == sess)
                        .map(|t| t.tab_id.clone());
                    let removed = tab_id.and_then(|tid| {
                        let key = state
                            .dialogs
                            .iter()
                            .find(|(_, d)| d.tab_id == tid)
                            .map(|(k, _)| k.clone())?;
                        state.dialogs.remove(&key)
                    });
                    removed.map(|d| {
                        let remaining = state.dialogs.values().cloned().collect::<Vec<_>>();
                        let closed = json!({
                            "dialogId": d.dialog_id,
                            "tabId": d.tab_id,
                            "type": d.dialog_type,
                            "message": d.message,
                            "defaultValue": d.default_value,
                            "by": "browser",
                            "accepted": accepted,
                        });
                        (remaining, closed)
                    })
                };
                if let Some((dialogs, closed)) = out {
                    let _ = self.events.send(CdpEvent::Dialogs {
                        dialogs,
                        closed: Some(closed),
                    });
                }
            }
            _ => {}
        }
    }
}

fn to_tab_dto(tab: &TabInternal) -> BrowserTabDto {
    BrowserTabDto {
        tab_id: tab.tab_id.clone(),
        url: tab.url.clone(),
        title: tab.title.clone(),
        active: tab.active,
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

fn parse_ws_json(
    message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
) -> LiveBrowserResult<Value> {
    match message {
        Some(Ok(Message::Text(text))) => serde_json::from_str(text.as_str())
            .map_err(|_| LiveBrowserError::gateway("Browser sent invalid debugging JSON")),
        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => Err(LiveBrowserError::gateway(
            "Browser debugging connection closed",
        )),
        _ => Ok(Value::Null),
    }
}

fn valid_browser_path(path: &str) -> bool {
    path.strip_prefix("/devtools/browser/").is_some_and(|id| {
        !id.is_empty()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn read_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_MAGIC) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    (width > 0 && height > 0).then_some((width, height))
}
