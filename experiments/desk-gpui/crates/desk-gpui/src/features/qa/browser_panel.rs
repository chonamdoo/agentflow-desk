use crate::theme::dim;
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::render_wrap_row_tight;
use desk_ui_kit::lang_format;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::qa_browser::{
    QaBrowserAssertRequest, QaBrowserAssertResponse, QaBrowserCreateRequest, QaBrowserDiagnostics,
    QaBrowserInput, QaBrowserInputKind, QaBrowserPreset, QaBrowserSessionSummary,
    QaBrowserSessionsResponse, QaMobileDevice, QaMobileDevicesResponse, QaMobileInput,
    QaMobileInputKind,
};
use desk_protocol::{CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, DeskClient};
use gpui::{
    App, Bounds, Context, Div, ElementId, Entity, FocusHandle, FontWeight, KeyDownEvent,
    MouseButton, Pixels, Point, Render, ScrollHandle, SharedString, Stateful, Task, Window, div,
    prelude::*, px, rgb, rgba,
};
use tokio::runtime::Runtime;

use super::browser_backend::{
    BrowserAction, BrowserCommand, BrowserTarget, BrowserUpdate, execute_mobile_boot,
    execute_mobile_discover, execute_mobile_input, execute_mobile_poll, execute_mobile_shutdown,
    execute_web_action, execute_web_discover, execute_web_poll, execute_web_start,
};
use super::browser_field::{BrowserField, FieldSubmitted};
use super::browser_frame::{BrowserFrame, map_canvas_point_to_viewport};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors,
    primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::render_block_scroll_viewport;

const FRAME_INTERVAL: Duration = Duration::from_millis(700);
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(6);
const ADDRESS_HINT: (&str, &str) = ("페이지 주소", "Page address");
const INPUT_TEXT_HINT: (&str, &str) = (
    "페이지나 기기에 입력할 텍스트",
    "Text to enter on the page or device",
);
const EXPECTED_TEXT_HINT: (&str, &str) = (
    "페이지에 있어야 할 텍스트 (선택)",
    "Text the page should contain (optional)",
);
const PRESETS: [(QaBrowserPreset, &str, &str); 4] = [
    (QaBrowserPreset::Desktop, "데스크톱", "Desktop"),
    (QaBrowserPreset::Iphone, "iPhone", "iPhone"),
    (QaBrowserPreset::Android, "Android", "Android"),
    (QaBrowserPreset::Tablet, "태블릿", "Tablet"),
];
const DEFAULT_IOS_TOUCH_BLOCKED_REASON: &str = "iOS 시뮬레이터 터치·텍스트 입력 도구를 사용할 수 없어 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 비활성화되었습니다.";
const DEFAULT_IOS_TOUCH_BLOCKED_REASON_EN: &str = "iOS Simulator touch and text input tools aren't available, so only boot, app launch, and screen capture work. Automatic touch and text input are off.";
const DEFAULT_DEVICE_TOUCH_BLOCKED_REASON: &str =
    "이 기기는 현재 화면 보기만 지원하며 터치와 텍스트 자동 입력은 지원되지 않습니다.";
const DEFAULT_DEVICE_TOUCH_BLOCKED_REASON_EN: &str = "This device only supports viewing the screen. Automatic touch and text input aren't supported.";
const DEVICES_UNAVAILABLE_TOUCH_BLOCKED_REASON: &str =
    "기기 상태를 다시 확인할 때까지 터치와 텍스트 입력이 비활성화되었습니다.";
const DEVICES_UNAVAILABLE_TOUCH_BLOCKED_REASON_EN: &str =
    "Touch and text input are off until the device status is checked again.";

pub type BrowserRequestHandler = Arc<dyn Fn(u64, BrowserCommand) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticsTab {
    Console,
    Network,
    Assert,
}

#[derive(Default)]
enum PendingEdit {
    #[default]
    None,
    Address(String),
    Text(String),
}

pub struct QaBrowserPanel {
    pub display_lang: NaraDisplayLang,
    request: BrowserRequestHandler,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    capabilities: Option<Capabilities>,
    queued_commands: Vec<(u64, BrowserCommand)>,
    theme: ThemeMode,
    project_id: Option<String>,
    polling: Option<Task<()>>,
    serial: u64,
    pending_discovery: Option<(u64, Option<String>)>,
    pending_web_discovery: Option<(u64, Option<String>)>,
    pending_mobile_discovery: Option<u64>,
    last_discovery: Option<Instant>,
    pending_action: Option<(u64, PendingEdit)>,
    pending_open_url: Option<String>,
    pending_mobile_target: Option<(Option<String>, Option<String>)>,
    pending_frame: Option<(u64, u64)>,
    preview_generation: u64,
    available: Option<bool>,
    pub sessions: Vec<QaBrowserSessionSummary>,
    pub devices: Vec<QaMobileDevice>,
    device: Option<QaMobileDevice>,
    prefer_web_mode: bool,
    preset: QaBrowserPreset,
    pub session: Option<QaBrowserSessionSummary>,
    frame: Option<BrowserFrame>,
    canvas_focus: FocusHandle,
    address: Entity<BrowserField>,
    text: Entity<BrowserField>,
    expected_text: Entity<BrowserField>,
    pub diagnostics_tab: Option<DiagnosticsTab>,
    pub diagnostics: Option<QaBrowserDiagnostics>,
    assertion: Option<QaBrowserAssertResponse>,
    device_scroll: ScrollHandle,
    session_scroll: ScrollHandle,
    pub drawer_scroll: ScrollHandle,
    error_details_open: bool,
    error_scroll: ScrollHandle,
    action_error: Option<String>,
    pub status: Option<String>,
    discovery_error: Option<String>,
    devices_error: Option<String>,
    frame_error: Option<String>,
    diagnostics_error: Option<String>,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl QaBrowserPanel {
    pub fn new(request: BrowserRequestHandler, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| BrowserField::new(ADDRESS_HINT.0, cx));
        let text = cx.new(|cx| BrowserField::new(INPUT_TEXT_HINT.0, cx));
        let expected_text = cx.new(|cx| BrowserField::new(EXPECTED_TEXT_HINT.0, cx));
        cx.subscribe(&address, |this, _, _: &FieldSubmitted, cx| {
            this.submit_address(cx)
        })
        .detach();
        cx.subscribe(&text, |this, _, _: &FieldSubmitted, cx| {
            this.submit_text(cx)
        })
        .detach();
        cx.subscribe(&expected_text, |this, _, _: &FieldSubmitted, cx| {
            this.run_assertion(cx)
        })
        .detach();
        cx.on_release(|this, cx| this.clear_frame(cx)).detach();

        Self {
            display_lang: NaraDisplayLang::Ko,
            request,
            client_slot: None,
            runtime: None,
            capabilities: None,
            queued_commands: Vec::new(),
            theme: ThemeMode::Dark,
            project_id: None,
            polling: None,
            serial: 0,
            pending_discovery: None,
            pending_web_discovery: None,
            pending_mobile_discovery: None,
            last_discovery: None,
            pending_action: None,
            pending_open_url: None,
            pending_mobile_target: None,
            pending_frame: None,
            preview_generation: 0,
            available: None,
            sessions: Vec::new(),
            devices: Vec::new(),
            device: None,
            prefer_web_mode: false,
            preset: QaBrowserPreset::default(),
            session: None,
            frame: None,
            canvas_focus: cx.focus_handle(),
            address,
            text,
            expected_text,
            diagnostics_tab: None,
            diagnostics: None,
            assertion: None,
            device_scroll: ScrollHandle::new(),
            session_scroll: ScrollHandle::new(),
            drawer_scroll: ScrollHandle::new(),
            error_details_open: false,
            error_scroll: ScrollHandle::new(),
            action_error: None,
            status: None,
            discovery_error: None,
            devices_error: None,
            frame_error: None,
            diagnostics_error: None,
            layout_probe: None,
        }
    }

    pub fn set_display_lang(&mut self, lang: NaraDisplayLang, cx: &mut Context<Self>) {
        self.display_lang = lang;
        for (field, (ko, en)) in [
            (&self.address, ADDRESS_HINT),
            (&self.text, INPUT_TEXT_HINT),
            (&self.expected_text, EXPECTED_TEXT_HINT),
        ] {
            field.update(cx, |field, cx| field.set_placeholder(lang.text(ko, en), cx));
        }
        cx.notify();
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
    }

    fn spawn_browser_update<F>(&self, id: u64, cx: &mut Context<Self>, work: F)
    where
        F: std::future::Future<Output = Result<BrowserUpdate, String>> + Send + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    view.apply_update(id, result, cx);
                });
            }
        })
        .detach();
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            self.capabilities = capabilities;
            self.last_discovery = None;
            cx.notify();
        }
    }

    fn is_capability_available(&self, id: CapabilityId) -> bool {
        let Some(caps) = self.capabilities.as_ref() else {
            return false;
        };
        if caps.schema != CAPABILITIES_SCHEMA {
            return false;
        }
        matches!(caps.items.get(id.id()), Some(CapabilityState::Available))
    }

    pub fn set_context(
        &mut self,
        visible: bool,
        mode: ThemeMode,
        project_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.project_id.as_deref() != project_id {
            self.project_id = project_id.map(str::to_owned);
        }
        if self.theme != mode {
            self.theme = mode;
            for field in [&self.address, &self.text, &self.expected_text] {
                field.update(cx, |field, cx| field.set_theme(mode, cx));
            }
            cx.notify();
        }
        if visible == self.polling.is_some() {
            return;
        }
        if !visible {
            self.polling = None;
            self.reset_preview(cx);
            return;
        }

        self.discover(cx);
        self.poll_frame(cx);
        cx.notify();
        self.polling = Some(cx.spawn(async |panel, cx| {
            loop {
                cx.background_executor().timer(FRAME_INTERVAL).await;
                if panel
                    .update(cx, |this, cx| {
                        if this
                            .last_discovery
                            .is_none_or(|last| last.elapsed() >= DISCOVERY_INTERVAL)
                        {
                            this.discover(cx);
                        }
                        this.poll_frame(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    pub fn apply_update(
        &mut self,
        id: u64,
        result: Result<BrowserUpdate, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some((pending, generation)) = self.pending_frame
            && pending == id
        {
            self.pending_frame = None;
            if self.polling.is_some() {
                if generation == self.preview_generation {
                    self.apply_preview(result, cx);
                } else {
                    self.poll_frame(cx);
                }
            }
        } else if self
            .pending_web_discovery
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
            && matches!(result, Ok(BrowserUpdate::WebInventory(..)) | Err(_))
        {
            let active_at_request = self
                .pending_web_discovery
                .take()
                .and_then(|(_, session)| session);
            match result {
                Ok(BrowserUpdate::WebInventory(browsers)) => {
                    self.apply_browsers_inventory(browsers, active_at_request.as_deref(), cx);
                }
                Err(error) => {
                    self.discovery_error = Some(error.clone());
                    if self.pending_mobile_discovery == Some(id) {
                        self.pending_mobile_discovery = None;
                        self.mark_devices_unavailable(error);
                    }
                }
                Ok(_) => {}
            }
        } else if self.pending_mobile_discovery == Some(id)
            && matches!(result, Ok(BrowserUpdate::MobileInventory(..)) | Err(_))
        {
            self.pending_mobile_discovery = None;
            match result {
                Ok(BrowserUpdate::MobileInventory(devices)) => {
                    self.apply_devices_inventory(devices, cx);
                }
                Err(error) => {
                    self.mark_devices_unavailable(error);
                }
                Ok(_) => {}
            }
        } else if self
            .pending_discovery
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            let active_at_request = self
                .pending_discovery
                .take()
                .and_then(|(_, session)| session);
            self.apply_inventory(result, active_at_request.as_deref(), cx);
        } else if self
            .pending_action
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            let edit = self
                .pending_action
                .take()
                .map(|(_, edit)| edit)
                .unwrap_or_default();
            self.apply_action(result, edit, cx);
            if let Some(queued_url) = self.pending_open_url.take() {
                self.open_loopback_url(queued_url, cx);
            } else if self.polling.is_some() {
                self.poll_frame(cx);
            }
        } else {
            return;
        }
        cx.notify();
    }

    fn apply_inventory(
        &mut self,
        result: Result<BrowserUpdate, String>,
        active_at_request: Option<&str>,
        cx: &mut App,
    ) {
        let (browsers, devices) = match result {
            Ok(BrowserUpdate::Inventory { browsers, devices }) => (browsers, devices),
            Err(error) => {
                self.discovery_error = Some(error.clone());
                self.mark_devices_unavailable(error);
                return;
            }
            _ => return,
        };
        self.apply_browsers_inventory(browsers, active_at_request, cx);
        self.apply_devices_inventory(devices, cx);
    }

    fn apply_browsers_inventory(
        &mut self,
        browsers: Result<QaBrowserSessionsResponse, String>,
        active_at_request: Option<&str>,
        cx: &mut App,
    ) {
        match browsers {
            Ok(inventory) => {
                self.available = Some(inventory.browser_available);
                self.sessions = inventory
                    .sessions
                    .into_iter()
                    .filter(|item| !item.session_id.is_empty())
                    .collect();
                self.discovery_error = None;
                if let Some(active) = &self.session
                    && active_at_request == Some(active.session_id.as_str())
                    && self.pending_action.is_none()
                    && !self
                        .sessions
                        .iter()
                        .any(|item| item.session_id == active.session_id)
                {
                    self.clear_session(cx);
                }
            }
            Err(error) => self.discovery_error = Some(error),
        }
    }

    fn apply_devices_inventory(
        &mut self,
        devices: Result<QaMobileDevicesResponse, String>,
        cx: &mut App,
    ) {
        match devices {
            Ok(inventory) => {
                self.devices = inventory
                    .devices
                    .into_iter()
                    .filter(|item| !item.device_id.is_empty())
                    .collect();
                sort_mobile_devices(&mut self.devices);
                if let Some(device) = &mut self.device {
                    if let Some(current) = self.devices.iter().find(|item| {
                        item.platform == device.platform
                            && item.device_id == device.device_id
                            && is_device_running(item)
                    }) {
                        if current.can_touch {
                            self.status = None;
                        }
                        *device = current.clone();
                    } else {
                        self.select_device(None, cx);
                    }
                }
                if let Some(selected) = resolve_inventory_mobile_selection(
                    &self.devices,
                    self.prefer_web_mode,
                    &mut self.pending_mobile_target,
                    self.device.is_some(),
                    self.session.is_some(),
                    self.pending_open_url.is_some(),
                ) {
                    self.select_device(Some(selected), cx);
                    self.poll_frame(cx);
                }
                self.devices_error = None;
            }
            Err(error) => self.mark_devices_unavailable(error),
        }
    }

    fn mark_devices_unavailable(&mut self, error: String) {
        if let Some(device) = &mut self.device {
            device.can_touch = false;
        }
        self.devices_error = Some(error);
    }

    fn apply_action(
        &mut self,
        result: Result<BrowserUpdate, String>,
        edit: PendingEdit,
        cx: &mut App,
    ) {
        let lang = self.display_lang;
        match result {
            Ok(BrowserUpdate::Session(session)) if !session.session_id.is_empty() => {
                self.apply_session(session, &edit, cx);
            }
            Ok(BrowserUpdate::Session(_)) => {
                self.action_error = Some(
                    lang.text(
                        "브라우저 세션 ID가 비어 있어요.",
                        "The browser session ID is empty.",
                    )
                    .to_string(),
                );
                return;
            }
            Ok(BrowserUpdate::Closed(id)) => {
                self.sessions.retain(|session| session.session_id != id);
                self.clear_session(cx);
                self.last_discovery = None;
                self.pending_discovery = None;
                self.pending_web_discovery = None;
            }
            Ok(BrowserUpdate::Assertion(assertion)) => self.assertion = Some(assertion),
            Ok(BrowserUpdate::DeviceInputAccepted) => {}
            Ok(BrowserUpdate::DeviceBootRequested) => {
                self.last_discovery = None;
                self.pending_discovery = None;
                self.pending_web_discovery = None;
                self.pending_mobile_discovery = None;
                self.discover(cx);
            }
            Ok(BrowserUpdate::DeviceShutdownRequested(platform, device_id)) => {
                self.pending_mobile_target = None;
                if self.device.as_ref().is_some_and(|current| {
                    current.platform == platform && current.device_id == device_id
                }) {
                    self.enter_web_mode(cx);
                }
                self.last_discovery = None;
                self.pending_discovery = None;
                self.pending_web_discovery = None;
                self.pending_mobile_discovery = None;
                self.discover(cx);
            }
            Ok(_) => return,
            Err(error) => {
                self.action_error = Some(error);
                return;
            }
        }
        if let PendingEdit::Text(sent) = edit {
            self.text.update(cx, |field, cx| {
                if field.text() == sent {
                    field.set_text("", cx);
                }
            });
        }
        self.action_error = None;
    }

    fn apply_session(
        &mut self,
        session: QaBrowserSessionSummary,
        edit: &PendingEdit,
        cx: &mut App,
    ) {
        let previous = self.session.as_ref();
        let address_is_current = match previous {
            Some(old) => self.address.read(cx).text() == old.url,
            None => matches!(edit, PendingEdit::None),
        };
        let address_was_submitted =
            matches!(edit, PendingEdit::Address(sent) if sent == self.address.read(cx).text());
        let previous_preview = previous.map(|old| (old.url.as_str(), old.width, old.height));
        if previous_preview != Some((session.url.as_str(), session.width, session.height)) {
            self.assertion = None;
            self.reset_preview(cx);
        }
        if address_is_current || address_was_submitted {
            self.address
                .update(cx, |field, cx| field.set_text(&session.url, cx));
        }
        if let Some((preset, ..)) = PRESETS
            .iter()
            .find(|(preset, ..)| preset.as_str() == session.preset)
        {
            self.preset = *preset;
        }
        self.session = Some(session);
    }

    fn apply_preview(&mut self, result: Result<BrowserUpdate, String>, cx: &mut App) {
        let lang = self.display_lang;
        let (frame, diagnostics) = match result {
            Ok(BrowserUpdate::Preview { frame, diagnostics }) => (frame, diagnostics),
            Err(error) => {
                self.frame_error = Some(error);
                return;
            }
            _ => return,
        };
        if let Some(diagnostics) = diagnostics {
            match diagnostics {
                Ok(diagnostics)
                    if self.session.as_ref().is_some_and(|current| {
                        diagnostics.session.session_id == current.session_id
                    }) =>
                {
                    self.apply_session(diagnostics.session.clone(), &PendingEdit::None, cx);
                    self.diagnostics = Some(diagnostics);
                    self.diagnostics_error = None;
                }
                Ok(_) => {
                    self.diagnostics_error = Some(
                        lang.text(
                            "세션 진단을 확인할 수 없어요.",
                            "Session diagnostics aren't available.",
                        )
                        .to_string(),
                    )
                }
                Err(error) => self.diagnostics_error = Some(error),
            }
        }
        match frame {
            Ok(frame) => {
                if let Some(frame) = frame {
                    self.clear_frame(cx);
                    self.frame = Some(frame);
                }
                self.frame_error = None;
            }
            Err(error) => self.frame_error = Some(error),
        }
    }

    fn send(&mut self, command: BrowserCommand, _cx: &mut App) -> u64 {
        self.serial += 1;
        if self.client_slot.is_some() {
            self.queued_commands.push((self.serial, command));
        } else {
            (self.request)(self.serial, command);
        }
        self.serial
    }

    fn discover(&mut self, cx: &mut App) {
        if self.client_slot.is_some() {
            if self.pending_web_discovery.is_none() && self.pending_mobile_discovery.is_none() {
                self.last_discovery = Some(Instant::now());
                let active = self
                    .session
                    .as_ref()
                    .map(|session| session.session_id.clone());
                let id = self.send(BrowserCommand::Discover, cx);
                self.pending_web_discovery = Some((id, active));
                self.pending_mobile_discovery = Some(id);
            }
        } else if self.pending_discovery.is_none() {
            self.last_discovery = Some(Instant::now());
            let active = self
                .session
                .as_ref()
                .map(|session| session.session_id.clone());
            self.pending_discovery = Some((self.send(BrowserCommand::Discover, cx), active));
        }
    }

    fn poll_frame(&mut self, cx: &mut App) {
        if self.pending_frame.is_some() || self.pending_action.is_some() {
            return;
        }
        let target = if let Some(device) = &self.device {
            if !is_device_running(device) {
                return;
            }
            BrowserTarget::Device(device.platform, device.device_id.clone())
        } else if let Some(session) = &self.session {
            BrowserTarget::Web(session.session_id.clone())
        } else {
            return;
        };
        let previous = self.frame.as_ref().map(|frame| frame.png.clone());
        let id = self.send(BrowserCommand::Poll(target, previous), cx);
        self.pending_frame = Some((id, self.preview_generation));
    }

    fn start_action(&mut self, command: BrowserCommand, edit: PendingEdit, cx: &mut Context<Self>) {
        if self.pending_action.is_some() {
            return;
        }
        self.preview_generation += 1;
        self.action_error = None;
        self.status = None;
        self.pending_action = Some((self.send(command, cx), edit));
        cx.notify();
    }

    fn clear_session(&mut self, cx: &mut App) {
        self.session = None;
        self.diagnostics = None;
        self.diagnostics_error = None;
        self.assertion = None;
        if self.device.is_none() {
            self.reset_preview(cx);
        }
    }

    fn clear_frame(&mut self, cx: &mut App) {
        if let Some(frame) = self.frame.take() {
            cx.defer(move |cx| cx.drop_image(frame.image, None));
        }
    }

    fn reset_preview(&mut self, cx: &mut App) {
        self.preview_generation += 1;
        self.frame_error = None;
        self.clear_frame(cx);
    }

    fn send_web(&mut self, action: BrowserAction, edit: PendingEdit, cx: &mut Context<Self>) {
        if let Some(session) = &self.session
            && self.device.is_none()
        {
            self.start_action(
                BrowserCommand::Web(session.session_id.clone(), action),
                edit,
                cx,
            );
        }
    }

    pub fn open_loopback_url(&mut self, url: String, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let trimmed = url.trim().to_string();
        if !crate::backend::is_allowed_local_browser_url(&trimmed)
            || !crate::media_preview::is_allowed_loopback_preview_url(&trimmed)
        {
            self.action_error = Some(
                lang.text(
                    "로컬 주소(127.0.0.1 또는 localhost)만 브라우저에서 열 수 있어요.",
                    "Only local addresses (127.0.0.1 or localhost) can open in the browser.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.enter_web_mode(cx);
        self.address
            .update(cx, |field, cx| field.set_text(&trimmed, cx));
        if self.pending_action.is_some() {
            self.pending_open_url = Some(trimmed);
            cx.notify();
            return;
        }
        self.submit_address(cx);
    }

    fn start_browser(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() || self.device.is_some() || self.available == Some(false) {
            return;
        }
        let draft = self.address.read(cx).text().to_string();
        let url = (!draft.trim().is_empty()).then(|| draft.trim().to_string());
        let request = QaBrowserCreateRequest {
            url,
            preset: Some(self.preset.as_str().to_string()),
            project_id: self.project_id.clone(),
        };
        self.start_action(
            BrowserCommand::Start(request),
            PendingEdit::Address(draft),
            cx,
        );
    }

    fn submit_address(&mut self, cx: &mut Context<Self>) {
        if self.session.is_none() {
            self.start_browser(cx);
            return;
        }
        let draft = self.address.read(cx).text().to_string();
        if draft.trim().is_empty() {
            return;
        }
        self.send_web(
            BrowserAction::Navigate(draft.trim().to_string()),
            PendingEdit::Address(draft),
            cx,
        );
    }

    fn resume_session(&mut self, session: QaBrowserSessionSummary, cx: &mut Context<Self>) {
        if self.pending_action.is_some() || self.session.is_some() {
            return;
        }
        self.apply_session(session, &PendingEdit::None, cx);
        self.poll_frame(cx);
        cx.notify();
    }

    fn select_preset(&mut self, preset: QaBrowserPreset, cx: &mut Context<Self>) {
        if self.pending_action.is_some() {
            return;
        }
        self.enter_web_mode(cx);
        if let Some(action) = change_preset(&mut self.preset, self.session.is_some(), preset) {
            self.send_web(action, PendingEdit::None, cx);
        }
        cx.notify();
    }

    pub fn focus_mobile_device(
        &mut self,
        platform: Option<String>,
        device_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.prefer_web_mode = false;
        self.pending_open_url = None;
        if let Some(matched) =
            pick_running_mobile_device(&self.devices, platform.as_deref(), device_id.as_deref())
        {
            self.pending_mobile_target = None;
            self.select_device(Some(matched), cx);
            self.poll_frame(cx);
        } else {
            self.pending_mobile_target = Some((platform, device_id));
        }
        self.discover(cx);
        cx.notify();
    }

    fn enter_web_mode(&mut self, cx: &mut App) {
        self.prefer_web_mode = true;
        self.pending_mobile_target = None;
        self.select_device(None, cx);
    }

    fn select_device(&mut self, device: Option<QaMobileDevice>, cx: &mut App) {
        if device.is_some() {
            self.prefer_web_mode = false;
            self.pending_mobile_target = None;
        }
        if self.device == device {
            return;
        }
        self.device = device;
        self.action_error = None;
        self.status = None;
        self.reset_preview(cx);
    }

    fn boot_device(&mut self, device: QaMobileDevice, cx: &mut Context<Self>) {
        if self.pending_action.is_some()
            || self.devices_error.is_some()
            || is_device_running(&device)
            || is_device_booting(&device)
        {
            return;
        }
        self.start_action(
            BrowserCommand::BootDevice(device.platform, device.device_id),
            PendingEdit::None,
            cx,
        );
    }

    fn shutdown_device(&mut self, device: QaMobileDevice, cx: &mut Context<Self>) {
        if self.pending_action.is_some()
            || self.devices_error.is_some()
            || !can_shutdown_device(&device)
        {
            return;
        }
        self.pending_mobile_target = None;
        if self.device.as_ref().is_some_and(|current| {
            current.platform == device.platform && current.device_id == device.device_id
        }) {
            self.enter_web_mode(cx);
        }
        self.start_action(
            BrowserCommand::ShutdownDevice(device.platform, device.device_id),
            PendingEdit::None,
            cx,
        );
    }

    fn blocked_device_touch_reason(&self) -> Option<String> {
        let lang = self.display_lang;
        self.device
            .as_ref()
            .filter(|device| !device.can_touch)
            .map(|device| device_touch_blocked_reason(device, self.devices_error.is_some(), lang))
    }

    fn surface_touch_blocked_status(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(reason) = self.blocked_device_touch_reason() else {
            return false;
        };
        self.status = Some(reason);
        cx.notify();
        true
    }

    pub(crate) fn handle_canvas_mouse_down(
        &mut self,
        position: Point<Pixels>,
        bounds: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface_touch_blocked_status(cx) {
            return;
        }
        let Some(point) = bounds.and_then(|bounds| self.frame_point(position, bounds)) else {
            return;
        };
        if !self.can_input() {
            return;
        }
        self.canvas_focus.focus(window);
        let mut input = QaBrowserInput::new(QaBrowserInputKind::Click);
        (input.x, input.y) = (Some(point.0), Some(point.1));
        self.send_input(input, PendingEdit::None, cx);
    }

    fn can_input(&self) -> bool {
        self.pending_action.is_none()
            && self
                .device
                .as_ref()
                .map_or(self.session.is_some(), |device| device.can_touch)
    }

    fn send_input(&mut self, input: QaBrowserInput, edit: PendingEdit, cx: &mut Context<Self>) {
        if self.surface_touch_blocked_status(cx) {
            return;
        }
        if !self.can_input() {
            return;
        }
        if let Some(device) = &self.device {
            let kind = match input.kind {
                QaBrowserInputKind::Click => QaMobileInputKind::Tap,
                QaBrowserInputKind::Text => QaMobileInputKind::Text,
                _ => return,
            };
            let request = QaMobileInput {
                kind,
                x: input.x,
                y: input.y,
                text: input.text,
            };
            self.start_action(
                BrowserCommand::DeviceInput(device.platform, device.device_id.clone(), request),
                edit,
                cx,
            );
        } else {
            self.send_web(BrowserAction::Input(input), edit, cx);
        }
    }

    pub(crate) fn submit_text(&mut self, cx: &mut Context<Self>) {
        if self.surface_touch_blocked_status(cx) {
            return;
        }
        let text = self.text.read(cx).text().to_string();
        if text.trim().is_empty() {
            return;
        }
        let mut input = QaBrowserInput::new(QaBrowserInputKind::Text);
        input.text = Some(text.clone());
        self.send_input(input, PendingEdit::Text(text), cx);
    }

    fn run_assertion(&mut self, cx: &mut Context<Self>) {
        let text = self.expected_text.read(cx).text().trim();
        let request = QaBrowserAssertRequest {
            text_contains: (!text.is_empty()).then(|| text.to_string()),
            selector_visible: None,
            no_console_errors: Some(true),
        };
        self.send_web(BrowserAction::Assert(request), PendingEdit::None, cx);
    }

    fn frame_point(&self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> Option<(f64, f64)> {
        let frame = self.frame.as_ref()?;
        let width = f64::from(frame.width);
        let height = f64::from(frame.height);
        let (x, y) = map_canvas_point_to_viewport(
            (position.x - bounds.left()).to_f64(),
            (position.y - bounds.top()).to_f64(),
            bounds.size.width.to_f64(),
            bounds.size.height.to_f64(),
            width,
            height,
        )?;
        if self.device.is_none()
            && let Some(session) = &self.session
            && session.width > 0
            && session.height > 0
        {
            return Some((
                x * f64::from(session.width) / width,
                y * f64::from(session.height) / height,
            ));
        }
        Some((x, y))
    }

    fn send_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.device.is_some()
            || self.pending_action.is_some()
            || event.keystroke.modifiers.secondary()
        {
            return;
        }
        let key = match event.keystroke.key.as_str() {
            "enter" => "Enter",
            "tab" => "Tab",
            "space" => " ",
            "escape" => "Escape",
            "backspace" => "Backspace",
            "delete" => "Delete",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            "home" => "Home",
            "end" => "End",
            "pageup" => "PageUp",
            "pagedown" => "PageDown",
            _ => return,
        };
        let mut input = QaBrowserInput::new(QaBrowserInputKind::Key);
        input.key = Some(key.to_string());
        self.send_input(input, PendingEdit::None, cx);
        cx.stop_propagation();
    }
}

impl QaBrowserPanel {
    fn render_toolbar(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let lang = self.display_lang;
        let ready = self.pending_action.is_none();
        let web_avail = self.is_capability_available(CapabilityId::QaHeadlessBrowser);
        let mobile_avail = self.is_capability_available(CapabilityId::QaMobileTooling);
        if let Some(device) = &self.device {
            let shutdown_device = device.clone();
            let capability = device_capability_label(device, self.devices_error.is_none(), lang);
            let show_shutdown = can_shutdown_device(device);
            let shutdown_enabled = show_shutdown && ready && self.devices_error.is_none();
            return div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(device.name.clone()),
                        )
                        .child(div().flex_shrink_0().child(status_pill(
                            palette,
                            "·",
                            capability,
                            StatusTone::Idle,
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .flex_shrink_0()
                        .when(mobile_avail, |actions| {
                            actions.when(show_shutdown, |actions| {
                                actions.child(
                                    shutdown_control(
                                        "qa-browser-active-device-shutdown",
                                        shutdown_enabled,
                                        palette,
                                        lang,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.shutdown_device(shutdown_device.clone(), cx);
                                        },
                                    )),
                                )
                            })
                        })
                        .child(
                            control(
                                "qa-browser-web-mode",
                                lang.text("웹 보기", "Web view"),
                                ready,
                                false,
                                palette,
                            )
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.pending_action.is_none() {
                                    this.enter_web_mode(cx);
                                    cx.notify();
                                }
                            })),
                        ),
                );
        }
        let mut toolbar = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U));
        if self.session.is_none() {
            return toolbar.child(self.address.clone()).child(
                div()
                    .flex()
                    .items_center()
                    .when(web_avail, |row| {
                        row.child(
                            control(
                                "qa-browser-start",
                                lang.text("브라우저 시작", "Start browser"),
                                ready && self.available != Some(false),
                                true,
                                palette,
                            )
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, _, cx| this.start_browser(cx))),
                        )
                    })
                    .when(!web_avail, |row| {
                        row.child(status_pill(
                            palette,
                            "○",
                            lang.text("브라우저 QA 비활성화", "Browser QA is off"),
                            StatusTone::Idle,
                        ))
                    }),
            );
        }

        toolbar = toolbar.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(div().flex_1().min_w_0().child(self.address.clone()))
                .child(
                    control(
                        "qa-browser-go",
                        lang.text("이동", "Go"),
                        ready,
                        true,
                        palette,
                    )
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| this.submit_address(cx))),
                ),
        );
        let back = control("qa-browser-back", "←", ready, false, palette).on_click(cx.listener(
            |this, _, _, cx| {
                this.send_input(
                    QaBrowserInput::new(QaBrowserInputKind::Back),
                    PendingEdit::None,
                    cx,
                );
            },
        ));
        let reload = control(
            "qa-browser-reload",
            lang.text("새로고침", "Refresh"),
            ready,
            false,
            palette,
        )
        .child(icon_svg(
            IconName::Refresh,
            type_scale::UI,
            rgb(palette.fg2).into(),
        ))
        .on_click(cx.listener(|this, _, _, cx| {
            this.send_input(
                QaBrowserInput::new(QaBrowserInputKind::Reload),
                PendingEdit::None,
                cx,
            );
        }));
        let close = control(
            "qa-browser-close",
            lang.text("종료", "End"),
            ready,
            false,
            palette,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.send_web(BrowserAction::Close, PendingEdit::None, cx);
        }));
        toolbar.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::S1U))
                .child(back)
                .child(reload)
                .child(close),
        )
    }

    fn render_presets(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let lang = self.display_lang;
        if self.device.is_some() {
            return None;
        }
        let ready = self.pending_action.is_none();
        let presets = PRESETS.map(|(preset, ko, en)| {
            let label = lang.text(ko, en);
            let selected = self.device.is_none() && self.preset == preset;
            control(preset.as_str(), label, ready, selected, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.select_preset(preset, cx)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(section_label(
                    lang.text("화면 크기", "Screen size"),
                    palette,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S1U))
                        .children(presets),
                ),
        )
    }

    fn render_devices(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let lang = self.display_lang;
        let ready = self.pending_action.is_none();
        let devices_ok = self.devices_error.is_none();
        let mobile_avail = self.is_capability_available(CapabilityId::QaMobileTooling);
        let devices = self.devices.iter().enumerate().map(|(index, device)| {
            let running = is_device_running(device);
            let booting = is_device_booting(device);
            let (glyph, state_label, state_tone) = device_state_badge(device, lang);
            let badge = status_pill(palette, glyph, state_label, state_tone);
            let device = device.clone();
            let label = format!("{} · {}", device.platform.display_label(), device.name);
            if running {
                let selected = self.device.as_ref().is_some_and(|current| {
                    current.platform == device.platform && current.device_id == device.device_id
                });
                let select_target = device.clone();
                let shutdown_target = device.clone();
                let show_shutdown = can_shutdown_device(&device);
                let shutdown_enabled = show_shutdown && ready && devices_ok;
                return div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .max_w_full()
                    .child(
                        control(
                            ("qa-browser-device", index),
                            label,
                            mobile_avail && ready && devices_ok,
                            selected,
                            palette,
                        )
                        .child(badge)
                        .when(mobile_avail, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                if this.pending_action.is_none()
                                    && this.devices_error.is_none()
                                    && is_device_running(&select_target)
                                {
                                    this.select_device(Some(select_target.clone()), cx);
                                    this.poll_frame(cx);
                                    cx.notify();
                                }
                            }))
                        }),
                    )
                    .when(mobile_avail, |row| {
                        row.when(show_shutdown, |row| {
                            row.child(
                                shutdown_control(
                                    ("qa-browser-device-shutdown", index),
                                    shutdown_enabled,
                                    palette,
                                    lang,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.shutdown_device(shutdown_target.clone(), cx);
                                    },
                                )),
                            )
                        })
                    });
            }
            let boot_enabled = mobile_avail && ready && devices_ok && !booting;
            div()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .max_w_full()
                .px(px(space::S1_5U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .border_1()
                .border_color(rgba(palette.line))
                .bg(rgb(palette.s2))
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            if let Some(b) = children.first().copied() {
                                map.insert(device_probe_key(index, 0), b);
                            }
                            if let Some(b) = children.get(1).copied() {
                                map.insert(device_probe_key(index, 1), b);
                            }
                            if let Some(b) = children.get(2).copied() {
                                map.insert(device_probe_key(index, 2), b);
                            }
                        }
                    })
                })
                .child(badge)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(label),
                )
                .child(
                    control(
                        ("qa-browser-device-boot", index),
                        lang.text("켜기", "Turn on"),
                        boot_enabled,
                        false,
                        palette,
                    )
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .when(mobile_avail, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.boot_device(device.clone(), cx);
                        }))
                    }),
                )
        });
        let empty = self.devices.is_empty();
        let running_count = self.devices.iter().filter(|d| is_device_running(d)).count();
        let devices_heading = if running_count > 0 {
            lang_format!(
                lang,
                "가상 기기 · {running_count}개 실행 중 (안 쓰면 끄기로 메모리 절약)",
                "Virtual devices · {running_count} running (turn off unused ones to save memory)"
            )
        } else {
            lang.text(
                "가상 기기 (필요할 때만 켜기)",
                "Virtual devices (turn on only when needed)",
            )
            .to_string()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(box_bounds) = children.get(1).copied()
                    {
                        map.insert("qa-device-list-box", box_bounds);
                    }
                })
            })
            .child(section_label(devices_heading, palette))
            .child(
                div()
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock()
                                && let Some(inner) = children.first().copied()
                            {
                                map.insert("qa-device-list-inner", inner);
                            }
                        })
                    })
                    .id("qa-browser-device-list")
                    .block()
                    .w_full()
                    .min_h_0()
                    .max_h(px(dim::legacy::D140))
                    .overflow_y_scroll()
                    .track_scroll(&self.device_scroll)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .gap(px(space::S1U))
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock() {
                                        for (ix, bounds) in children.iter().copied().enumerate() {
                                            if let Some(key) = device_row_probe_key(ix) {
                                                map.insert(key, bounds);
                                            }
                                        }
                                    }
                                })
                            })
                            .children(devices),
                    ),
            )
            .when(empty && self.devices_error.is_none(), |element| {
                element.child(section_label(
                    lang.text("감지된 기기가 없어요.", "No devices found."),
                    palette,
                ))
            })
    }

    fn render_sessions(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let lang = self.display_lang;
        if !self.is_capability_available(CapabilityId::QaHeadlessBrowser)
            || self.session.is_some()
            || self.device.is_some()
            || self.sessions.is_empty()
        {
            return None;
        }
        let ready = self.pending_action.is_none();
        let sessions = self.sessions.iter().enumerate().map(|(index, session)| {
            let label = if session.title.is_empty() {
                &session.url
            } else {
                &session.title
            };
            let session = session.clone();
            control(
                ("qa-browser-session", index),
                label.clone(),
                ready,
                false,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.resume_session(session.clone(), cx)))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(section_label(
                    lang.text("열려 있는 브라우저", "Open browsers"),
                    palette,
                ))
                .child(
                    div()
                        .id("qa-browser-session-list")
                        .block()
                        .w_full()
                        .min_h_0()
                        .max_h(px(space::legacy::PX56))
                        .overflow_y_scroll()
                        .track_scroll(&self.session_scroll)
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .gap(px(space::S1U))
                                .children(sessions),
                        ),
                ),
        )
    }

    fn render_canvas(
        &self,
        window: &Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.display_lang;
        let focused = self.canvas_focus.is_focused(window);
        let mut canvas = div()
            .id("qa-browser-canvas")
            .relative()
            .flex_1()
            .min_h(px(dim::legacy::D88))
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(palette.sunk))
            .border(px(border::FOCUS))
            .border_color(if focused {
                rgb(palette.ring)
            } else {
                rgba(palette.line)
            })
            .rounded(px(radius::MD));
        let Some(frame) = &self.frame else {
            let label = if self.device.is_some() || self.session.is_some() {
                if self.frame_error.is_some() {
                    lang.text("화면을 불러오지 못했어요.", "Couldn't load the screen.")
                } else {
                    lang.text("화면을 불러오는 중이에요.", "Loading the screen.")
                }
            } else if self.available == Some(false) {
                lang.text(
                    "서버에서 실행할 수 있는 브라우저를 찾지 못했어요.",
                    "The server found no browser it can run.",
                )
            } else {
                lang.text(
                    "브라우저를 시작하거나 기기를 선택하세요.",
                    "Start a browser or select a device.",
                )
            };
            if self.device.as_ref().is_some_and(|device| !device.can_touch) {
                canvas = canvas.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.surface_touch_blocked_status(cx);
                    }),
                );
            }
            return canvas.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(space::S2U))
                    .text_center()
                    .child(section_label(label, palette)),
            );
        };

        if self.can_input() {
            canvas = canvas.cursor_pointer();
        }
        let measured = Rc::new(Cell::new(None));
        let click_bounds = measured.clone();
        let wheel_bounds = measured.clone();
        canvas
            .track_focus(&self.canvas_focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.send_key(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    this.handle_canvas_mouse_down(event.position, click_bounds.get(), window, cx);
                }),
            )
            .on_scroll_wheel(
                cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                    if this.device.is_some() {
                        return;
                    }
                    let Some((x, y)) = wheel_bounds
                        .get()
                        .and_then(|bounds| this.frame_point(event.position, bounds))
                    else {
                        return;
                    };
                    let delta = event.delta.pixel_delta(px(type_scale::LH_BODY)).y.to_f64();
                    if delta == 0.0 {
                        return;
                    }
                    let mut input = QaBrowserInput::new(QaBrowserInputKind::Wheel);
                    (input.x, input.y, input.delta_y) = (Some(x), Some(y), Some(-delta));
                    this.send_input(input, PendingEdit::None, cx);
                    cx.stop_propagation();
                }),
            )
            .child(frame.render(move |bounds| measured.set(Some(bounds))))
    }

    fn render_touch_blocked_notice(
        &self,
        device: &QaMobileDevice,
        palette: &'static ThemePalette,
    ) -> Stateful<Div> {
        let lang = self.display_lang;
        let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
        let reason = self.status.clone().unwrap_or_else(|| {
            device_touch_blocked_reason(device, self.devices_error.is_some(), lang)
        });
        let pill_label = if self.status.is_some() {
            lang.text("입력 차단됨", "Input blocked")
        } else {
            lang.text("화면 보기 전용", "View only")
        };
        div()
            .id("qa-browser-touch-blocked-banner")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .flex_shrink_0()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::SM))
            .bg(bg)
            .border_1()
            .border_color(border)
            .child(
                render_wrap_row_tight()
                    .child(status_pill(palette, "!", pill_label, StatusTone::Needs))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(lang.text(
                                "터치 · 텍스트 입력 비활성화",
                                "Touch and text input are off",
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(reason),
            )
    }

    fn render_request_status(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let lang = self.display_lang;
        let (label, error) = if let Some(error) = &self.action_error {
            (
                lang.text("요청을 처리하지 못했어요.", "Couldn't process the request."),
                error,
            )
        } else if let Some(error) = &self.frame_error {
            (
                lang.text("화면을 갱신하지 못했어요.", "Couldn't refresh the screen."),
                error,
            )
        } else if let Some(error) = &self.discovery_error {
            (
                lang.text(
                    "브라우저 목록을 불러오지 못했어요.",
                    "Couldn't load the browser list.",
                ),
                error,
            )
        } else if let Some(error) = &self.devices_error {
            (
                lang.text(
                    "기기 목록을 불러오지 못했어요.",
                    "Couldn't load the device list.",
                ),
                error,
            )
        } else {
            return None;
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.failed))
                                .child(label),
                        )
                        .child(
                            control(
                                "qa-browser-error-details",
                                lang.text("문제 해결 정보", "Troubleshooting"),
                                true,
                                self.error_details_open,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error_details_open = !this.error_details_open;
                                cx.notify();
                            })),
                        ),
                )
                .when(self.error_details_open, |element| {
                    element.child(
                        div()
                            .max_h(px(space::legacy::PX52))
                            .flex()
                            .flex_col()
                            .child(render_block_scroll_viewport(
                                "qa-browser-error-scroll",
                                &self.error_scroll,
                                diagnostic_line(error.clone(), palette, true),
                            )),
                    )
                }),
        )
    }

    fn render_diagnostics(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let lang = self.display_lang;
        let console_errors = self
            .session
            .as_ref()
            .map_or(0, |session| session.console_error_count);
        let tabs = [
            (
                DiagnosticsTab::Console,
                "qa-browser-console",
                lang.text("콘솔", "Console"),
            ),
            (
                DiagnosticsTab::Network,
                "qa-browser-network",
                lang.text("네트워크", "Network"),
            ),
            (
                DiagnosticsTab::Assert,
                "qa-browser-assert",
                lang.text("QA 검사", "QA check"),
            ),
        ]
        .map(|(tab, id, label)| {
            control(id, label, true, self.diagnostics_tab == Some(tab), palette)
                .flex_shrink_0()
                .when(
                    tab == DiagnosticsTab::Console && console_errors > 0,
                    |button| {
                        button.child(status_pill(
                            palette,
                            "!",
                            console_errors.to_string(),
                            StatusTone::Failed,
                        ))
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.diagnostics_tab = (this.diagnostics_tab != Some(tab)).then_some(tab);
                    this.drawer_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }))
        });
        let mut drawer = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_h_0()
            .min_w_0()
            .w_full()
            .gap(px(space::S1_5U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .pt(px(space::S1_5U))
            .child(div().flex().flex_wrap().gap(px(space::S1U)).children(tabs));
        if let Some(tab) = self.diagnostics_tab {
            drawer = drawer
                .h(gpui::relative(0.20))
                .min_h(px(dim::legacy::D84))
                .max_h(px(dim::legacy::D160))
                .child(render_block_scroll_viewport(
                    "qa-browser-diagnostics-scroll",
                    &self.drawer_scroll,
                    self.render_diagnostic_body(tab, palette, cx),
                ));
        }
        drawer
    }

    fn render_diagnostic_body(
        &self,
        tab: DiagnosticsTab,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let body = div().w_full().min_w_0().text_size(px(type_scale::XS2));
        if tab == DiagnosticsTab::Assert {
            return body.child(self.render_assertion(palette, cx));
        }
        if let Some(error) = &self.diagnostics_error {
            return body.child(diagnostic_line(error.clone(), palette, true));
        }
        let Some(diagnostics) = &self.diagnostics else {
            return body.child(section_label(
                lang.text("진단을 불러오는 중이에요.", "Loading diagnostics."),
                palette,
            ));
        };
        match tab {
            DiagnosticsTab::Console if !diagnostics.console.is_empty() => {
                body.children(diagnostics.console.iter().map(|entry| {
                    diagnostic_line(
                        format!("[{}] {}", entry.level, entry.text),
                        palette,
                        entry.level == "error",
                    )
                }))
            }
            DiagnosticsTab::Network if !diagnostics.network_errors.is_empty() => {
                body.children(diagnostics.network_errors.iter().map(|entry| {
                    let status = entry.status.map_or_else(
                        || lang.text("요청 실패", "Request failed").to_string(),
                        |status| status.to_string(),
                    );
                    diagnostic_line(
                        format!("{status} {} {}", entry.url, entry.error_text),
                        palette,
                        true,
                    )
                }))
            }
            _ => body.child(section_label(
                lang.text("표시할 항목이 없어요.", "Nothing to show."),
                palette,
            )),
        }
    }

    fn render_assertion(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let lang = self.display_lang;
        let web_avail = self.is_capability_available(CapabilityId::QaHeadlessBrowser);
        let ready = web_avail && self.session.is_some() && self.pending_action.is_none();
        div()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(self.expected_text.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .when(web_avail, |row| {
                        row.child(
                            control(
                                "qa-browser-run-assertion",
                                lang.text(
                                    "콘솔 오류와 텍스트 확인",
                                    "Check console errors and text",
                                ),
                                ready,
                                true,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.run_assertion(cx))),
                        )
                    })
                    .when_some(self.assertion.as_ref(), |row, result| {
                        let (label, glyph, tone) = if result.passed {
                            ("PASS", "✓", StatusTone::Done)
                        } else {
                            ("FAIL", "!", StatusTone::Failed)
                        };
                        row.child(status_pill(palette, glyph, label, tone))
                    }),
            )
            .when_some(self.assertion.as_ref(), |body, result| {
                body.children(result.checks.iter().map(|check| {
                    diagnostic_line(
                        format!("{} · {}", check.name, check.detail),
                        palette,
                        !check.passed,
                    )
                }))
            })
    }
}

impl Render for QaBrowserPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.display_lang;
        let web_avail = self.is_capability_available(CapabilityId::QaHeadlessBrowser);
        let mobile_avail = self.is_capability_available(CapabilityId::QaMobileTooling);
        if let Some(slot) = self.client_slot.clone()
            && self.runtime.is_some()
        {
            let client = slot.lock().ok().and_then(|g| g.clone());
            for (id, cmd) in std::mem::take(&mut self.queued_commands) {
                match cmd {
                    BrowserCommand::Discover => {
                        if web_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => Ok(execute_web_discover(&c).await),
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self
                            .pending_web_discovery
                            .as_ref()
                            .is_some_and(|(p, _)| *p == id)
                        {
                            self.pending_web_discovery = None;
                        }
                        if mobile_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => Ok(execute_mobile_discover(&c).await),
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_mobile_discovery == Some(id) {
                            self.pending_mobile_discovery = None;
                        }
                    }
                    BrowserCommand::Start(req) => {
                        if web_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => execute_web_start(&c, req).await,
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_action.as_ref().is_some_and(|(p, _)| *p == id) {
                            self.pending_action = None;
                        }
                    }
                    BrowserCommand::Web(session_id, action) => {
                        if web_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => {
                                        execute_web_action(&c, &session_id, action, lang).await
                                    }
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_action.as_ref().is_some_and(|(p, _)| *p == id) {
                            self.pending_action = None;
                        }
                    }
                    BrowserCommand::Poll(BrowserTarget::Web(session_id), prev) => {
                        if web_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => Ok(execute_web_poll(&c, &session_id, prev).await),
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_frame.is_some_and(|(p, _)| p == id) {
                            self.pending_frame = None;
                        }
                    }
                    BrowserCommand::BootDevice(platform, device_id) => {
                        if mobile_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => {
                                        execute_mobile_boot(&c, platform, &device_id, lang).await
                                    }
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_action.as_ref().is_some_and(|(p, _)| *p == id) {
                            self.pending_action = None;
                        }
                    }
                    BrowserCommand::ShutdownDevice(platform, device_id) => {
                        if mobile_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => {
                                        execute_mobile_shutdown(&c, platform, device_id, lang).await
                                    }
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_action.as_ref().is_some_and(|(p, _)| *p == id) {
                            self.pending_action = None;
                        }
                    }
                    BrowserCommand::DeviceInput(platform, device_id, req) => {
                        if mobile_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => {
                                        execute_mobile_input(&c, platform, &device_id, req, lang)
                                            .await
                                    }
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_action.as_ref().is_some_and(|(p, _)| *p == id) {
                            self.pending_action = None;
                        }
                    }
                    BrowserCommand::Poll(BrowserTarget::Device(platform, device_id), prev) => {
                        if mobile_avail {
                            let client = client.clone();
                            self.spawn_browser_update(id, cx, async move {
                                match client {
                                    Some(c) => {
                                        Ok(execute_mobile_poll(&c, platform, &device_id, prev)
                                            .await)
                                    }
                                    None => Err(lang
                                        .text(
                                            "서버에 연결되지 않았어요.",
                                            "Not connected to the server.",
                                        )
                                        .to_string()),
                                }
                            });
                        } else if self.pending_frame.is_some_and(|(p, _)| p == id) {
                            self.pending_frame = None;
                        }
                    }
                }
            }
        }
        let palette = ThemePalette::for_mode(self.theme);
        let top = div()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .flex_shrink()
            .child(self.render_toolbar(palette, cx))
            .children(self.render_presets(palette, cx))
            .child(self.render_devices(palette, cx))
            .children(self.render_sessions(palette, cx))
            .children(self.render_request_status(palette, cx));
        div()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("qa-browser-top", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("qa-browser-canvas", b);
                        }
                        if let Some(b) = children.get(2).copied() {
                            map.insert("qa-browser-input-row", b);
                        }
                        if let Some(b) = children.get(3).copied() {
                            map.insert("qa-browser-drawer", b);
                        }
                    }
                })
            })
            .id("qa-browser-panel")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .gap(px(space::S2U))
            .p(px(space::S2U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg))
            .bg(rgb(palette.s1))
            .child(top)
            .child(self.render_canvas(window, palette, cx))
            .when_some(
                self.device.as_ref().filter(|device| !device.can_touch),
                |panel, device| panel.child(self.render_touch_blocked_notice(device, palette)),
            )
            .when(
                self.device
                    .as_ref()
                    .map_or(self.session.is_some(), |device| device.can_touch),
                |panel| {
                    let enabled = self.can_input();
                    panel.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .flex_shrink_0()
                            .child(div().flex_1().min_w_0().child(self.text.clone()))
                            .child(
                                control(
                                    "qa-browser-send-text",
                                    lang.text("입력", "Enter"),
                                    enabled,
                                    false,
                                    palette,
                                )
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| this.submit_text(cx))),
                            ),
                    )
                },
            )
            .when(self.device.is_none() && self.session.is_some(), |panel| {
                panel.child(self.render_diagnostics(palette, cx))
            })
    }
}

fn device_row_probe_key(index: usize) -> Option<&'static str> {
    match index {
        0 => Some("qa-device-row-0"),
        1 => Some("qa-device-row-1"),
        2 => Some("qa-device-row-2"),
        3 => Some("qa-device-row-3"),
        _ => None,
    }
}

fn device_probe_key(index: usize, child: usize) -> &'static str {
    match (index, child) {
        (2, 0) => "qa-device-row-2-badge",
        (2, 1) => "qa-device-row-2-label",
        (2, 2) => "qa-device-row-2-boot",
        (3, 0) => "qa-device-row-3-badge",
        (3, 1) => "qa-device-row-3-label",
        (3, 2) => "qa-device-row-3-boot",
        _ => "qa-device-row-other",
    }
}

fn is_device_running(device: &QaMobileDevice) -> bool {
    matches!(
        device.state.trim().to_ascii_lowercase().as_str(),
        "device" | "booted" | "ready"
    )
}

fn is_device_booting(device: &QaMobileDevice) -> bool {
    device.state.trim().eq_ignore_ascii_case("booting")
}

fn can_shutdown_device(device: &QaMobileDevice) -> bool {
    if !is_device_running(device) {
        return false;
    }
    match device.platform {
        desk_protocol::QaPlatform::Ios => true,
        desk_protocol::QaPlatform::Android => device.device_id.starts_with("emulator-"),
    }
}

fn sort_mobile_devices(devices: &mut [QaMobileDevice]) {
    devices.sort_by_key(|device| {
        if is_device_running(device) {
            0u8
        } else if is_device_booting(device) {
            1u8
        } else {
            2u8
        }
    });
}

fn pick_running_mobile_device(
    devices: &[QaMobileDevice],
    platform: Option<&str>,
    device_id: Option<&str>,
) -> Option<QaMobileDevice> {
    let norm_platform = platform.map(|p| p.trim().to_ascii_lowercase());
    let norm_id = device_id
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.starts_with("avd:"));
    if let Some(id) = norm_id
        && let Some(exact) = devices.iter().find(|d| {
            is_device_running(d)
                && d.device_id == id
                && norm_platform
                    .as_deref()
                    .is_none_or(|p| d.platform.as_str() == p)
        })
    {
        return Some(exact.clone());
    }
    if let Some(plat) = norm_platform.as_deref()
        && let Some(by_plat) = devices
            .iter()
            .find(|d| is_device_running(d) && d.platform.as_str() == plat)
    {
        return Some(by_plat.clone());
    }
    devices.iter().find(|d| is_device_running(d)).cloned()
}

fn resolve_inventory_mobile_selection(
    devices: &[QaMobileDevice],
    prefer_web_mode: bool,
    pending_mobile_target: &mut Option<(Option<String>, Option<String>)>,
    has_active_device: bool,
    has_active_session: bool,
    has_pending_open_url: bool,
) -> Option<QaMobileDevice> {
    if prefer_web_mode {
        return None;
    }
    if let Some((target_platform, target_id)) = pending_mobile_target.as_ref() {
        let matched =
            pick_running_mobile_device(devices, target_platform.as_deref(), target_id.as_deref());
        if matched.is_some() {
            *pending_mobile_target = None;
        }
        return matched;
    }
    if !has_active_device && !has_active_session && !has_pending_open_url {
        return pick_running_mobile_device(devices, None, None);
    }
    None
}

fn device_state_badge(
    device: &QaMobileDevice,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    if is_device_running(device) {
        ("●", lang.text("실행 중", "Running"), StatusTone::Done)
    } else if is_device_booting(device) {
        ("◐", lang.text("부팅 중", "Booting"), StatusTone::Running)
    } else {
        ("○", lang.text("종료됨", "Off"), StatusTone::Idle)
    }
}

fn device_capability_label(
    device: &QaMobileDevice,
    devices_ok: bool,
    lang: NaraDisplayLang,
) -> &'static str {
    if is_device_running(device) && device.can_touch && devices_ok {
        lang.text("터치 가능", "Touch available")
    } else {
        lang.text("화면 보기 전용", "View only")
    }
}

fn device_touch_blocked_reason(
    device: &QaMobileDevice,
    devices_error: bool,
    lang: NaraDisplayLang,
) -> String {
    if let Some(reason) = device
        .touch_blocked_reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
    {
        return reason.to_string();
    }
    if devices_error {
        return lang
            .text(
                DEVICES_UNAVAILABLE_TOUCH_BLOCKED_REASON,
                DEVICES_UNAVAILABLE_TOUCH_BLOCKED_REASON_EN,
            )
            .to_string();
    }
    match device.platform {
        desk_protocol::QaPlatform::Ios => lang
            .text(
                DEFAULT_IOS_TOUCH_BLOCKED_REASON,
                DEFAULT_IOS_TOUCH_BLOCKED_REASON_EN,
            )
            .to_string(),
        desk_protocol::QaPlatform::Android => lang
            .text(
                DEFAULT_DEVICE_TOUCH_BLOCKED_REASON,
                DEFAULT_DEVICE_TOUCH_BLOCKED_REASON_EN,
            )
            .to_string(),
    }
}

fn change_preset(
    current: &mut QaBrowserPreset,
    session_active: bool,
    requested: QaBrowserPreset,
) -> Option<BrowserAction> {
    if !session_active {
        *current = requested;
        return None;
    }
    (*current != requested).then_some(BrowserAction::Viewport(requested))
}

fn section_label(text: impl Into<SharedString>, palette: &ThemePalette) -> Div {
    div()
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg3))
        .child(text.into())
}

fn diagnostic_line(text: String, palette: &ThemePalette, failed: bool) -> Div {
    div()
        .py(px(space::S0_5U))
        .max_w_full()
        .overflow_hidden()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .text_color(rgb(if failed { palette.failed } else { palette.fg2 }))
        .child(text)
}

fn shutdown_control(
    id: impl Into<ElementId>,
    enabled: bool,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Stateful<Div> {
    let (fg, bg, border) = if enabled {
        danger_pill_colors(palette)
    } else {
        (rgb(palette.fg4), rgb(palette.s2), rgba(palette.line2))
    };
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |button| button.cursor_pointer())
        .child(lang.text("끄기", "Turn off"))
}

fn control(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    enabled: bool,
    primary: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let (bg, fg) = if primary || !enabled {
        primary_action_style(palette, enabled)
    } else {
        (rgb(palette.s2), rgb(palette.fg))
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .flex_shrink_0()
        .max_w_full()
        .rounded(px(radius::SM))
        .border_1()
        .border_color(rgba(palette.line2))
        .bg(bg)
        .text_color(fg)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |button| button.cursor_pointer())
        .when(enabled && !primary, |button| {
            button.hover(|style| style.bg(rgb(palette.s3)))
        })
        .child(div().min_w_0().truncate().child(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_switch_is_local_when_idle_and_server_confirmed_when_running() {
        let mut selected = QaBrowserPreset::Desktop;
        assert!(change_preset(&mut selected, false, QaBrowserPreset::Iphone).is_none());
        assert_eq!(selected, QaBrowserPreset::Iphone);
        assert!(change_preset(&mut selected, true, QaBrowserPreset::Iphone).is_none());
        assert!(matches!(
            change_preset(&mut selected, true, QaBrowserPreset::Tablet),
            Some(BrowserAction::Viewport(QaBrowserPreset::Tablet))
        ));
        assert_eq!(selected, QaBrowserPreset::Iphone);
    }

    #[test]
    fn controls_use_active_palette_in_dark_and_light() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let mut primary = control("primary", "브라우저 시작", true, true, palette);
            let mut inactive = control("inactive", "네트워크", true, false, palette);
            let mut disabled = control("disabled", "이동", false, true, palette);
            assert_eq!(
                primary.style().background,
                Some(rgb(palette.action_bg).into())
            );
            assert_eq!(inactive.style().background, Some(rgb(palette.s2).into()));
            assert_eq!(
                disabled.style().text.as_ref().and_then(|text| text.color),
                Some(rgb(palette.fg4).into())
            );
        }
    }

    #[test]
    fn mobile_devices_sort_running_before_stopped_and_expose_clear_korean_labels() {
        use desk_protocol::QaPlatform;

        let mut devices = vec![
            QaMobileDevice {
                platform: QaPlatform::Android,
                device_id: "avd:Medium_Phone".to_string(),
                name: "Medium_Phone".to_string(),
                state: "stopped".to_string(),
                can_touch: false,
                touch_blocked_reason: None,
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "7224A642-4489-4042-9E66-212682FBA799".to_string(),
                name: "AF-Chat-QA".to_string(),
                state: "Shutdown".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(DEFAULT_IOS_TOUCH_BLOCKED_REASON.to_string()),
            },
            QaMobileDevice {
                platform: QaPlatform::Android,
                device_id: "emulator-5554".to_string(),
                name: "Medium_Phone".to_string(),
                state: "device".to_string(),
                can_touch: true,
                touch_blocked_reason: None,
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "19AF7BC2-8C14-4D0D-B748-EE4A40D85366".to_string(),
                name: "iPhone 18 Pro".to_string(),
                state: "Booted".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(DEFAULT_IOS_TOUCH_BLOCKED_REASON.to_string()),
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "BOOTING-IOS-1".to_string(),
                name: "iPhone 17".to_string(),
                state: "Booting".to_string(),
                can_touch: false,
                touch_blocked_reason: Some(DEFAULT_IOS_TOUCH_BLOCKED_REASON.to_string()),
            },
        ];
        sort_mobile_devices(&mut devices);
        let ids: Vec<&str> = devices.iter().map(|d| d.device_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "emulator-5554",
                "19AF7BC2-8C14-4D0D-B748-EE4A40D85366",
                "BOOTING-IOS-1",
                "avd:Medium_Phone",
                "7224A642-4489-4042-9E66-212682FBA799",
            ]
        );
        assert_eq!(
            device_state_badge(&devices[0], NaraDisplayLang::Ko).1,
            "실행 중"
        );
        assert_eq!(
            device_capability_label(&devices[0], true, NaraDisplayLang::Ko),
            "터치 가능"
        );
        assert_eq!(
            device_state_badge(&devices[1], NaraDisplayLang::Ko).1,
            "실행 중"
        );
        assert_eq!(
            device_capability_label(&devices[1], true, NaraDisplayLang::Ko),
            "화면 보기 전용"
        );
        assert_eq!(
            device_state_badge(&devices[2], NaraDisplayLang::Ko),
            ("◐", "부팅 중", StatusTone::Running)
        );
        assert!(is_device_booting(&devices[2]));
        assert_eq!(
            device_state_badge(&devices[3], NaraDisplayLang::Ko).1,
            "종료됨"
        );
        assert_eq!(
            device_state_badge(&devices[4], NaraDisplayLang::Ko).1,
            "종료됨"
        );

        assert_eq!(
            pick_running_mobile_device(&devices, Some("ios"), None).map(|d| d.device_id),
            Some("19AF7BC2-8C14-4D0D-B748-EE4A40D85366".to_string())
        );
        assert_eq!(
            pick_running_mobile_device(&devices, Some("android"), Some("avd:Medium_Phone"))
                .map(|d| d.device_id),
            Some("emulator-5554".to_string())
        );
        assert_eq!(
            pick_running_mobile_device(&devices, None, None).map(|d| d.device_id),
            Some("emulator-5554".to_string())
        );
        assert!(can_shutdown_device(&devices[0]));
        assert!(can_shutdown_device(&devices[1]));
        assert!(!can_shutdown_device(&devices[2]));
        assert!(!can_shutdown_device(&devices[3]));
        assert!(!can_shutdown_device(&QaMobileDevice {
            platform: QaPlatform::Android,
            device_id: "R3CW123456".to_string(),
            name: "Physical Galaxy".to_string(),
            state: "device".to_string(),
            can_touch: true,
            touch_blocked_reason: None,
        }));
    }

    #[test]
    fn inventory_selection_respects_prefer_web_mode_and_pending_mobile_target() {
        use desk_protocol::QaPlatform;

        let running_ios = QaMobileDevice {
            platform: QaPlatform::Ios,
            device_id: "19AF7BC2-8C14-4D0D-B748-EE4A40D85366".to_string(),
            name: "iPhone 18 Pro".to_string(),
            state: "Booted".to_string(),
            can_touch: false,
            touch_blocked_reason: Some(DEFAULT_IOS_TOUCH_BLOCKED_REASON.to_string()),
        };
        let stopped_android = QaMobileDevice {
            platform: QaPlatform::Android,
            device_id: "avd:Medium_Phone".to_string(),
            name: "Medium_Phone".to_string(),
            state: "stopped".to_string(),
            can_touch: false,
            touch_blocked_reason: None,
        };
        let devices = vec![running_ios.clone(), stopped_android];

        let mut pending = Some((Some("ios".to_string()), None));
        assert!(
            resolve_inventory_mobile_selection(&devices, true, &mut pending, false, false, false)
                .is_none()
        );
        assert!(pending.is_some());

        let mut cleared = None;
        assert!(
            resolve_inventory_mobile_selection(&devices, true, &mut cleared, false, false, false)
                .is_none()
        );

        let picked =
            resolve_inventory_mobile_selection(&devices, false, &mut pending, false, false, false);
        assert_eq!(picked, Some(running_ios.clone()));
        assert!(pending.is_none());

        let mut waiting_android = Some((Some("android".to_string()), None));
        let fallback_stopped = vec![QaMobileDevice {
            platform: QaPlatform::Android,
            device_id: "avd:Medium_Phone".to_string(),
            name: "Medium_Phone".to_string(),
            state: "booting".to_string(),
            can_touch: false,
            touch_blocked_reason: None,
        }];
        assert!(
            resolve_inventory_mobile_selection(
                &fallback_stopped,
                false,
                &mut waiting_android,
                false,
                false,
                false,
            )
            .is_none()
        );
        assert!(waiting_android.is_some());

        let mut no_target = None;
        assert_eq!(
            resolve_inventory_mobile_selection(
                &devices,
                false,
                &mut no_target,
                false,
                false,
                false
            ),
            Some(running_ios)
        );
        assert!(
            resolve_inventory_mobile_selection(&devices, false, &mut no_target, false, true, false)
                .is_none()
        );
        assert!(
            resolve_inventory_mobile_selection(&devices, false, &mut no_target, false, false, true)
                .is_none()
        );
    }

    #[test]
    fn shutdown_control_uses_danger_when_enabled_and_muted_when_disabled() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let (danger_fg, danger_bg, _) = danger_pill_colors(palette);
            let mut enabled = shutdown_control("enabled", true, palette, NaraDisplayLang::Ko);
            let mut disabled = shutdown_control("disabled", false, palette, NaraDisplayLang::Ko);
            assert_eq!(enabled.style().background, Some(danger_bg.into()));
            assert_eq!(
                enabled.style().text.as_ref().and_then(|text| text.color),
                Some(danger_fg.into())
            );
            assert_eq!(disabled.style().background, Some(rgb(palette.s2).into()));
            assert_eq!(
                disabled.style().text.as_ref().and_then(|text| text.color),
                Some(rgb(palette.fg4).into())
            );
        }
    }

    #[test]
    fn touch_blocked_reason_prefers_server_reason_and_falls_back_cleanly() {
        use desk_protocol::QaPlatform;

        let ios_with_reason = QaMobileDevice {
            platform: QaPlatform::Ios,
            device_id: "ios-1".to_string(),
            name: "iPhone 18".to_string(),
            state: "Booted".to_string(),
            can_touch: false,
            touch_blocked_reason: Some("custom server blocked reason".to_string()),
        };
        assert_eq!(
            device_touch_blocked_reason(&ios_with_reason, false, NaraDisplayLang::Ko),
            "custom server blocked reason"
        );

        let ios_without_reason = QaMobileDevice {
            touch_blocked_reason: Some("   ".to_string()),
            ..ios_with_reason.clone()
        };
        assert_eq!(
            device_touch_blocked_reason(&ios_without_reason, false, NaraDisplayLang::Ko),
            DEFAULT_IOS_TOUCH_BLOCKED_REASON
        );

        let android_unavailable = QaMobileDevice {
            platform: QaPlatform::Android,
            device_id: "emulator-5554".to_string(),
            name: "Pixel 8".to_string(),
            state: "device".to_string(),
            can_touch: false,
            touch_blocked_reason: None,
        };
        assert_eq!(
            device_touch_blocked_reason(&android_unavailable, true, NaraDisplayLang::Ko),
            DEVICES_UNAVAILABLE_TOUCH_BLOCKED_REASON
        );
        assert_eq!(
            device_touch_blocked_reason(&android_unavailable, false, NaraDisplayLang::Ko),
            DEFAULT_DEVICE_TOUCH_BLOCKED_REASON
        );
    }

    #[test]
    fn booted_ios_device_with_can_touch_enables_input_controls_and_label() {
        use desk_protocol::QaPlatform;

        let ios_ready = QaMobileDevice {
            platform: QaPlatform::Ios,
            device_id: "19AF7BC2-8C14-4D0D-B748-EE4A40D85366".to_string(),
            name: "iPhone 18 Pro".to_string(),
            state: "Booted".to_string(),
            can_touch: true,
            touch_blocked_reason: None,
        };
        assert_eq!(
            device_state_badge(&ios_ready, NaraDisplayLang::Ko).1,
            "실행 중"
        );
        assert_eq!(
            device_capability_label(&ios_ready, true, NaraDisplayLang::Ko),
            "터치 가능"
        );
        assert!(can_shutdown_device(&ios_ready));
        assert_eq!(
            pick_running_mobile_device(std::slice::from_ref(&ios_ready), Some("ios"), None)
                .map(|d| d.device_id),
            Some("19AF7BC2-8C14-4D0D-B748-EE4A40D85366".to_string())
        );
    }
}
