use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::live_surface::{
    LiveSurfaceFrameHeader, LiveSurfaceKey, LiveSurfaceNormalizedPoint, LiveSurfacePauseReason,
    LiveSurfaceState, LiveSurfaceStream, LiveSurfaceStreamEvent, LiveSurfaceViewerMode,
};
use desk_protocol::{Capabilities, DeskClient};
use gpui::{
    App, Bounds, Context, Div, Entity, FontWeight, MouseButton, Pixels, Point, SharedString,
    Stateful, Task, div, prelude::*, px, rgb, rgba,
};
use tokio::runtime::Runtime;
use tokio::task::AbortHandle;

use super::frame::{
    LiveSurfaceFrame, build_capture_filename, map_bounds_point_to_normalized_with_rotation,
    map_scroll_delta_with_rotation,
};
use super::state::{
    LiveSurfacePanelMode, LiveSurfaceViewState, surface_kind_label, surface_state_label,
};
use crate::features::qa::browser_field::{BrowserField, FieldSubmitted};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, dim, opacity, radius, space, status_pill,
    type_scale,
};
use crate::ui_components::nara::NaraDisplayLang;
use desk_ui_kit::lang_format;

const LIST_POLL_INTERVAL: Duration = Duration::from_secs(5);
const RECONNECT_DELAY: Duration = Duration::from_secs(1);
const MAX_RECONNECT_ATTEMPTS: u32 = 5;
const DEFAULT_MAX_FPS: u8 = 15;
const SWIPE_MIN_DISTANCE: f64 = 0.04;
const SWIPE_DURATION_MS: u32 = 250;

pub type PanelOpenHandler = Arc<dyn Fn() + Send + Sync>;
pub type PanelCloseHandler = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingMirrorAction {
    Key(LiveSurfaceKey),
    OpenTextInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaptureSnapshotGuard {
    surface_id: String,
    session_id: Option<String>,
    connection_generation: u64,
    stream_gen: u64,
    frame_generation: u64,
}

fn validate_capture_start(
    state: &LiveSurfaceViewState,
    current_stream_gen: u64,
    frame_surface_id: Option<&str>,
    frame_stream_gen: u64,
    frame_conn_gen: u64,
    frame_generation: Option<u64>,
) -> Option<CaptureSnapshotGuard> {
    let surface_id = state.active_surface_id.as_deref()?;
    if frame_surface_id != Some(surface_id)
        || frame_stream_gen != current_stream_gen
        || frame_conn_gen != state.connection_generation
        || !state.can_capture_frame(frame_generation)
    {
        return None;
    }
    Some(CaptureSnapshotGuard {
        surface_id: surface_id.to_owned(),
        session_id: state.session_id.clone(),
        connection_generation: state.connection_generation,
        stream_gen: current_stream_gen,
        frame_generation: frame_generation?,
    })
}

fn can_complete_capture(
    guard: &CaptureSnapshotGuard,
    state: &LiveSurfaceViewState,
    current_stream_gen: u64,
) -> bool {
    state.active_surface_id.as_deref() == Some(guard.surface_id.as_str())
        && state.session_id == guard.session_id
        && state.connection_generation == guard.connection_generation
        && current_stream_gen == guard.stream_gen
        && state.generation == guard.frame_generation
        && state.can_capture_frame(Some(state.generation))
}

const DEVICE_TEXT_HINT: &str = "기기에 보낼 텍스트";
const DEVICE_TEXT_HINT_EN: &str = "Text to send to the device";

fn drop_frame_images(frame: LiveSurfaceFrame, cx: &mut App) {
    let images = frame.take_images();
    cx.defer(move |cx| {
        for image in images {
            let _ = cx.drop_image(image, None);
        }
    });
}

pub struct LiveSurfacePanel {
    pub display_lang: NaraDisplayLang,
    pub state: LiveSurfaceViewState,
    frame: Option<LiveSurfaceFrame>,
    frame_surface_id: Option<String>,
    frame_stream_gen: u64,
    frame_conn_gen: u64,
    capture_feedback: Option<(String, bool)>,
    stream: Option<LiveSurfaceStream>,
    stream_task: Option<Task<()>>,
    connect_abort: Option<AbortHandle>,
    list_task: Option<Task<()>>,
    poll_timer_task: Option<Task<()>>,
    reconnect_task: Option<Task<()>>,
    list_in_flight: bool,
    deleting_surface_id: Option<String>,
    reconnect_attempts: u32,
    stream_paused_for_hidden: bool,
    panel_visible: bool,
    stream_gen: u64,
    list_gen: u64,
    input_seq: u64,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    theme: ThemeMode,
    text_field: Entity<BrowserField>,
    on_expand: Option<PanelOpenHandler>,
    on_collapse: Option<PanelCloseHandler>,
    menu_open: bool,
    switch_menu_open: bool,
    text_field_open: bool,
    pending_control_action: Option<PendingMirrorAction>,
    drag_start: Option<LiveSurfaceNormalizedPoint>,
}

impl LiveSurfacePanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let text_field = cx.new(|cx| BrowserField::new(DEVICE_TEXT_HINT, cx));
        cx.subscribe(&text_field, |this, _, _: &FieldSubmitted, cx| {
            this.send_text_from_field(cx);
        })
        .detach();
        cx.on_release(|this, cx| this.teardown_stream(cx)).detach();

        Self {
            display_lang: NaraDisplayLang::Ko,
            state: LiveSurfaceViewState::default(),
            frame: None,
            frame_surface_id: None,
            frame_stream_gen: 0,
            frame_conn_gen: 0,
            capture_feedback: None,
            stream: None,
            stream_task: None,
            connect_abort: None,
            list_task: None,
            poll_timer_task: None,
            reconnect_task: None,
            list_in_flight: false,
            deleting_surface_id: None,
            reconnect_attempts: 0,
            stream_paused_for_hidden: false,
            panel_visible: true,
            stream_gen: 0,
            list_gen: 0,
            input_seq: 0,
            client_slot: None,
            runtime: None,
            theme: ThemeMode::Dark,
            text_field,
            on_expand: None,
            on_collapse: None,
            menu_open: false,
            switch_menu_open: false,
            text_field_open: false,
            pending_control_action: None,
            drag_start: None,
        }
    }

    pub fn set_display_lang(&mut self, lang: NaraDisplayLang, cx: &mut Context<Self>) {
        self.display_lang = lang;
        self.state.display_lang = lang;
        self.text_field.update(cx, |field, cx| {
            field.set_placeholder(lang.text(DEVICE_TEXT_HINT, DEVICE_TEXT_HINT_EN), cx);
        });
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

    pub fn set_panel_handlers(
        &mut self,
        on_expand: PanelOpenHandler,
        on_collapse: PanelCloseHandler,
    ) {
        self.on_expand = Some(on_expand);
        self.on_collapse = Some(on_collapse);
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme != mode {
            self.theme = mode;
            self.text_field
                .update(cx, |field, cx| field.set_theme(mode, cx));
            cx.notify();
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.state.capabilities == capabilities {
            return;
        }
        self.state.capabilities = capabilities;
        if !self.state.has_live_surface_capability() {
            self.teardown_stream(cx);
            self.stop_list_polling();
            self.clear_device_input_and_confirm(cx);
            self.state.surfaces.clear();
            self.state.active_surface_id = None;
            self.state.mode = LiveSurfacePanelMode::Hidden;
            self.state.reset_stream_fields();
            if let Some(callback) = self.on_collapse.clone() {
                callback();
            }
            cx.notify();
            return;
        }
        if !self.state.has_remote_control_capability() {
            self.clear_device_input_and_confirm(cx);
            if self.state.holds_local_control_lease {
                let epoch = self.state.control_epoch;
                self.state.holds_local_control_lease = false;
                self.state.pending_claim_request = false;
                if let Some(stream) = &self.stream {
                    let _ = stream.release_control(epoch);
                }
            }
        }
        if self.state.apply_capabilities_filter() {
            self.teardown_stream(cx);
            if self.state.active_surface_id.is_some()
                && self.state.mode != LiveSurfacePanelMode::Hidden
            {
                self.ensure_stream_connected(cx);
            } else if let Some(callback) = self.on_collapse.clone() {
                callback();
            }
        }
        if self.state.session_id.is_some() && !self.list_in_flight && self.poll_timer_task.is_none()
        {
            self.refresh_list(cx);
        }
        cx.notify();
    }

    pub fn set_session(
        &mut self,
        next_session_id: Option<String>,
        connection_generation: u64,
        cx: &mut Context<Self>,
    ) {
        if self.state.session_id == next_session_id
            && self.state.connection_generation == connection_generation
        {
            return;
        }
        self.teardown_stream(cx);
        self.stop_list_polling();
        self.list_gen = self.list_gen.wrapping_add(1);
        self.deleting_surface_id = None;
        self.reconnect_attempts = 0;
        self.menu_open = false;
        self.switch_menu_open = false;
        self.text_field_open = false;
        self.pending_control_action = None;
        self.capture_feedback = None;
        self.state.text_notice = None;
        self.text_field
            .update(cx, |field, cx| field.set_text("", cx));
        self.state
            .reset_for_session(next_session_id.clone(), connection_generation);
        if let Some(callback) = self.on_collapse.clone() {
            callback();
        }
        if next_session_id.is_some() && self.state.has_live_surface_capability() {
            self.refresh_list(cx);
        }
        cx.notify();
    }

    pub fn set_panel_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.panel_visible == visible {
            return;
        }
        self.panel_visible = visible;
        self.sync_stream_pause_state(cx);
    }

    pub fn sync_after_slot_collapse(&mut self, cx: &mut Context<Self>) {
        self.sync_stream_pause_state(cx);
        cx.notify();
    }

    pub fn sync_after_slot_restore(&mut self, cx: &mut Context<Self>) {
        self.ensure_stream_connected(cx);
        self.sync_stream_pause_state(cx);
        cx.notify();
    }

    pub fn expand_to_right_panel(&mut self, cx: &mut Context<Self>) {
        self.state.expand_to_right_panel();
        if self.state.mode == LiveSurfacePanelMode::RightPanel {
            if let Some(callback) = self.on_expand.clone() {
                callback();
            }
            self.ensure_stream_connected(cx);
            self.sync_stream_pause_state(cx);
        }
        cx.notify();
    }

    pub fn collapse_to_pip(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.switch_menu_open = false;
        self.drag_start = None;
        self.state.collapse_to_pip();
        if let Some(callback) = self.on_collapse.clone() {
            callback();
        }
        self.sync_stream_pause_state(cx);
        cx.notify();
    }

    pub fn close_menu(&mut self) -> bool {
        if self.state.cancel_delete_confirmation() {
            return true;
        }
        let was_open = self.menu_open || self.switch_menu_open;
        self.menu_open = false;
        self.switch_menu_open = false;
        was_open
    }

    pub fn set_menu_suppressed(&mut self, suppressed: bool) {
        if suppressed {
            self.menu_open = false;
            self.switch_menu_open = false;
            self.state.cancel_delete_confirmation();
        }
    }

    fn clear_device_input_and_confirm(&mut self, cx: &mut Context<Self>) {
        self.text_field_open = false;
        self.pending_control_action = None;
        self.drag_start = None;
        self.state.text_notice = None;
        self.state.cancel_delete_confirmation();
        self.text_field
            .update(cx, |field, cx| field.set_text("", cx));
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.switch_menu_open = false;
        self.clear_device_input_and_confirm(cx);
        self.teardown_stream(cx);
        self.capture_feedback = None;
        self.state.error_message = None;
        self.state.dismiss();
        if let Some(callback) = self.on_collapse.clone() {
            callback();
        }
        cx.notify();
    }

    pub fn reopen_pip(&mut self, cx: &mut Context<Self>) {
        self.state.open_pip();
        if self.state.mode == LiveSurfacePanelMode::Pip {
            self.ensure_stream_connected(cx);
            self.sync_stream_pause_state(cx);
        }
        cx.notify();
    }

    fn sync_stream_pause_state(&mut self, _cx: &mut Context<Self>) {
        let should_pause = !self.panel_visible || self.state.mode == LiveSurfacePanelMode::Hidden;
        if let Some(stream) = &self.stream {
            if should_pause && !self.stream_paused_for_hidden {
                let reason = if !self.panel_visible {
                    LiveSurfacePauseReason::Backgrounded
                } else {
                    LiveSurfacePauseReason::Collapsed
                };
                if stream.pause(Some(reason)).is_ok() {
                    self.stream_paused_for_hidden = true;
                }
            } else if !should_pause && self.stream_paused_for_hidden {
                if stream.resume().is_ok() {
                    self.stream_paused_for_hidden = false;
                }
            }
        }
    }

    fn current_client(&self) -> Option<(DeskClient, Arc<Runtime>)> {
        let client = crate::backend::lock_client_slot(self.client_slot.as_ref()).ok()?;
        let runtime = self.runtime.as_ref()?.clone();
        Some((client, runtime))
    }

    fn next_input_id(&mut self, prefix: &str) -> String {
        self.input_seq = self.input_seq.wrapping_add(1);
        format!("{prefix}-{}", self.input_seq)
    }

    fn clear_frame(&mut self, cx: &mut App) {
        self.frame_surface_id = None;
        self.frame_stream_gen = 0;
        self.frame_conn_gen = 0;
        if let Some(frame) = self.frame.take() {
            drop_frame_images(frame, cx);
        }
    }

    fn can_capture_active_frame(&self) -> bool {
        validate_capture_start(
            &self.state,
            self.stream_gen,
            self.frame_surface_id.as_deref(),
            self.frame_stream_gen,
            self.frame_conn_gen,
            self.frame.as_ref().map(|frame| frame.generation),
        )
        .is_some()
    }

    fn capture_active_frame(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(guard) = validate_capture_start(
            &self.state,
            self.stream_gen,
            self.frame_surface_id.as_deref(),
            self.frame_stream_gen,
            self.frame_conn_gen,
            self.frame.as_ref().map(|frame| frame.generation),
        ) else {
            self.capture_feedback = Some((
                lang.text(
                    "현재 화면을 캡처할 수 없어요. 새 화면을 받은 뒤 다시 시도해 주세요.",
                    "Can't capture the current screen. Wait for a new frame and try again.",
                )
                .to_owned(),
                true,
            ));
            cx.notify();
            return;
        };
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        let bytes = frame.capture_bytes();
        let display_name = self
            .state
            .active_surface()
            .map(|surface| surface.display_name.as_str())
            .unwrap_or("surface");
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let suggested_name =
            build_capture_filename(display_name, frame.capture_extension(), timestamp_ms);
        let initial_dir = std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join("Downloads"))
            .filter(|path| path.is_dir())
            .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
            .unwrap_or_else(std::env::temp_dir);
        self.capture_feedback = None;
        let rx = cx.prompt_for_new_path(&initial_dir, Some(suggested_name.as_str()));
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |panel, cx| {
                let lang = panel.display_lang;
                match result {
                    Ok(Ok(Some(dest))) => {
                        if !can_complete_capture(&guard, &panel.state, panel.stream_gen) {
                            panel.capture_feedback = Some((
                                lang.text(
                                    "화면 상태가 바뀌어 캡처를 저장하지 않았어요.",
                                    "The screen changed, so the capture wasn't saved.",
                                )
                                .to_owned(),
                                true,
                            ));
                            cx.notify();
                            return;
                        }
                        match std::fs::write(&dest, bytes.as_ref()) {
                            Ok(()) => {
                                let file_name = dest
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .unwrap_or(suggested_name.as_str());
                                panel.capture_feedback = Some((
                                    lang_format!(
                                        lang,
                                        "화면을 저장했어요: {file_name}",
                                        "Saved capture: {file_name}"
                                    ),
                                    false,
                                ));
                            }
                            Err(err) => {
                                panel.capture_feedback = Some((
                                    lang_format!(
                                        lang,
                                        "캡처를 저장하지 못했어요: {err}",
                                        "Couldn't save the capture: {err}"
                                    ),
                                    true,
                                ));
                            }
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) => {
                        panel.capture_feedback = Some((
                            lang_format!(
                                lang,
                                "캡처 저장 창을 열지 못했어요: {err}",
                                "Couldn't open the save dialog: {err}"
                            ),
                            true,
                        ));
                    }
                    Err(_) => {
                        panel.capture_feedback = Some((
                            lang.text(
                                "캡처 저장 창이 닫혀 저장하지 못했어요.",
                                "The save dialog closed before the capture was saved.",
                            )
                            .to_owned(),
                            true,
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_list_polling(&mut self) {
        self.list_task = None;
        self.poll_timer_task = None;
        self.list_in_flight = false;
    }

    fn teardown_stream(&mut self, cx: &mut App) {
        self.stream_gen = self.stream_gen.wrapping_add(1);
        self.stream_task = None;
        self.reconnect_task = None;
        self.stream_paused_for_hidden = false;
        self.pending_control_action = None;
        self.drag_start = None;
        if let Some(handle) = self.connect_abort.take() {
            handle.abort();
        }
        if let Some(stream) = self.stream.take() {
            stream.close();
        }
        self.state.connected = false;
        self.state.stream_reconnecting = false;
        self.state.holds_local_control_lease = false;
        self.state.pending_claim_request = false;
        self.state.dropped_frames = 0;
        self.clear_frame(cx);
    }

    fn schedule_next_poll(&mut self, cx: &mut Context<Self>) {
        if self.state.session_id.is_none() || !self.state.has_live_surface_capability() {
            self.poll_timer_task = None;
            return;
        }
        self.poll_timer_task = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(LIST_POLL_INTERVAL).await;
            let _ = panel.update(cx, |this, cx| {
                this.poll_timer_task = None;
                if this.state.session_id.is_some()
                    && this.state.has_live_surface_capability()
                    && !this.list_in_flight
                {
                    this.refresh_list(cx);
                }
            });
        }));
    }

    fn schedule_reconnect(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.reconnect_task.is_some()
            || self.state.active_surface_id.is_none()
            || self.deleting_surface_id == self.state.active_surface_id
            || self.state.mode == LiveSurfacePanelMode::Hidden
            || !self.state.has_live_surface_capability()
        {
            return;
        }
        if self.reconnect_attempts >= MAX_RECONNECT_ATTEMPTS {
            self.state.state = LiveSurfaceState::Error;
            self.state.error_message = Some(
                lang.text(
                    "실행 화면에 다시 연결하지 못했어요. 새로고침해 주세요.",
                    "Couldn't reconnect to the live screen. Refresh it.",
                )
                .to_owned(),
            );
            cx.notify();
            return;
        }
        self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
        let delay = RECONNECT_DELAY;
        let req_sid = self.state.session_id.clone();
        let req_conn_gen = self.state.connection_generation;
        let req_surface_id = self.state.active_surface_id.clone();
        self.reconnect_task = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(delay).await;
            let _ = panel.update(cx, |this, cx| {
                this.reconnect_task = None;
                if this.state.session_id == req_sid
                    && this.state.connection_generation == req_conn_gen
                    && this.state.active_surface_id == req_surface_id
                    && this.state.mode != LiveSurfacePanelMode::Hidden
                    && this.state.has_live_surface_capability()
                {
                    this.ensure_stream_connected(cx);
                }
            });
        }));
    }

    pub fn refresh_list(&mut self, cx: &mut Context<Self>) {
        if self.list_in_flight || !self.state.has_live_surface_capability() {
            return;
        }
        let Some(session_id) = self.state.session_id.clone() else {
            return;
        };
        let Some((client, runtime)) = self.current_client() else {
            self.schedule_next_poll(cx);
            return;
        };
        self.list_in_flight = true;
        self.poll_timer_task = None;
        self.list_gen = self.list_gen.wrapping_add(1);
        let req_gen = self.list_gen;
        let req_conn_gen = self.state.connection_generation;
        let (tx, rx) = async_channel::bounded(1);
        let req_sid = session_id.clone();
        runtime.spawn(async move {
            let result = client.list_live_surfaces(&req_sid).await;
            let _ = tx.send(result).await;
        });
        self.list_task = Some(cx.spawn(async move |this, cx| {
            let outcome = rx.recv().await;
            let _ = this.update(cx, |panel, cx| {
                if !should_accept_list_response(
                    panel.list_gen,
                    req_gen,
                    panel.state.session_id.as_deref(),
                    &session_id,
                    panel.state.connection_generation,
                    req_conn_gen,
                ) {
                    return;
                }
                panel.list_in_flight = false;
                panel.list_task = None;
                if let Ok(result) = outcome {
                    match result {
                        Ok(list) => {
                            let prev_can_control = panel.state.can_control;
                            let prev_holds_lease = panel.state.holds_local_control_lease;
                            let prev_blocked = panel.state.is_blocked_display();
                            let prev_reconnecting =
                                panel.state.state == LiveSurfaceState::Reconnecting;
                            let active_changed = panel.state.apply_surface_list_preserving(
                                &session_id,
                                req_conn_gen,
                                list,
                                panel.deleting_surface_id.as_deref(),
                            );
                            if panel.state.active_surface_id.is_none() {
                                panel.clear_device_input_and_confirm(cx);
                                panel.teardown_stream(cx);
                                if let Some(callback) = panel.on_collapse.clone() {
                                    callback();
                                }
                            } else if active_changed {
                                panel.clear_device_input_and_confirm(cx);
                                panel.teardown_stream(cx);
                                if panel.state.mode != LiveSurfacePanelMode::Hidden {
                                    panel.ensure_stream_connected(cx);
                                }
                            } else {
                                if (!prev_blocked && panel.state.is_blocked_display())
                                    || (!prev_reconnecting
                                        && panel.state.state == LiveSurfaceState::Reconnecting)
                                {
                                    panel.clear_frame(cx);
                                    panel.clear_device_input_and_confirm(cx);
                                } else if (prev_can_control && !panel.state.can_control)
                                    || (prev_holds_lease && !panel.state.holds_local_control_lease)
                                {
                                    panel.clear_device_input_and_confirm(cx);
                                }
                                if panel.state.mode != LiveSurfacePanelMode::Hidden
                                    && panel.stream.is_none()
                                    && panel.stream_task.is_none()
                                    && panel.reconnect_task.is_none()
                                {
                                    panel.ensure_stream_connected(cx);
                                }
                            }
                        }
                        Err(err) => {
                            panel.state.apply_api_error(&err);
                        }
                    }
                }
                panel.schedule_next_poll(cx);
                cx.notify();
            });
        }));
    }

    fn ensure_stream_connected(&mut self, cx: &mut Context<Self>) {
        if self.stream.is_some()
            || self.stream_task.is_some()
            || !self.state.has_live_surface_capability()
        {
            return;
        }
        let Some(surface_id) = self.state.active_surface_id.clone() else {
            return;
        };
        if self.deleting_surface_id.as_deref() == Some(&surface_id) {
            return;
        }
        let Some((client, runtime)) = self.current_client() else {
            return;
        };
        let viewer_mode = match self.state.mode {
            LiveSurfacePanelMode::RightPanel => LiveSurfaceViewerMode::Expanded,
            LiveSurfacePanelMode::Pip | LiveSurfacePanelMode::Hidden => LiveSurfaceViewerMode::Pip,
        };
        self.reconnect_task = None;
        self.stream_gen = self.stream_gen.wrapping_add(1);
        let cur_stream_gen = self.stream_gen;
        let cur_conn_gen = self.state.connection_generation;
        self.state.state = LiveSurfaceState::Starting;
        self.state.error_message = None;
        let (tx, rx) = async_channel::bounded(16);
        let sid = surface_id.clone();
        let join = runtime.spawn(async move {
            let ticket = match client.issue_live_surface_ticket(&sid).await {
                Ok(t) => t,
                Err(err) => {
                    let _ = tx.send(StreamSignal::TicketFailed(err)).await;
                    return;
                }
            };
            let (stream, mut events) =
                match LiveSurfaceStream::connect(&client, &ticket, viewer_mode, DEFAULT_MAX_FPS)
                    .await
                {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = tx.send(StreamSignal::ConnectFailed(err)).await;
                        return;
                    }
                };
            let _ = tx
                .send(StreamSignal::Opened(Arc::new(Mutex::new(Some(stream)))))
                .await;
            while let Some(ev) = events.recv().await {
                if tx.send(StreamSignal::Event(ev)).await.is_err() {
                    break;
                }
            }
            let _ = tx.send(StreamSignal::ChannelEnded).await;
        });
        self.connect_abort = Some(join.abort_handle());
        self.stream_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(signal) = rx.recv().await {
                let keep_going = this
                    .update(cx, |panel, cx| {
                        if panel.stream_gen != cur_stream_gen
                            || panel.state.connection_generation != cur_conn_gen
                            || panel.state.active_surface_id.as_deref() != Some(&surface_id)
                        {
                            if let StreamSignal::Opened(slot) = signal
                                && let Ok(mut guard) = slot.lock()
                                && let Some(s) = guard.take()
                            {
                                s.close();
                            }
                            return false;
                        }
                        match signal {
                            StreamSignal::TicketFailed(err) | StreamSignal::ConnectFailed(err) => {
                                panel.connect_abort = None;
                                panel.stream_task = None;
                                panel.clear_frame(cx);
                                panel.clear_device_input_and_confirm(cx);
                                panel.state.connected = false;
                                panel.state.holds_local_control_lease = false;
                                panel.state.pending_claim_request = false;
                                panel.state.state = LiveSurfaceState::Error;
                                panel.state.apply_api_error(&err);
                                cx.notify();
                                return false;
                            }
                            StreamSignal::Opened(slot) => {
                                panel.connect_abort = None;
                                if let Ok(mut guard) = slot.lock() {
                                    panel.stream = guard.take();
                                }
                                panel.stream_paused_for_hidden = false;
                                panel.sync_stream_pause_state(cx);
                            }
                            StreamSignal::Event(ev) => {
                                panel.handle_stream_event(ev, cur_stream_gen, cur_conn_gen, cx);
                            }
                            StreamSignal::ChannelEnded => {
                                panel.handle_stream_lost(cx);
                                return false;
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn handle_stream_lost(&mut self, cx: &mut Context<Self>) {
        self.connect_abort = None;
        self.stream_task = None;
        self.stream_paused_for_hidden = false;
        if let Some(stream) = self.stream.take() {
            stream.close();
        }
        self.clear_frame(cx);
        self.clear_device_input_and_confirm(cx);
        self.state.connected = false;
        self.state.stream_reconnecting = false;
        self.state.holds_local_control_lease = false;
        self.state.pending_claim_request = false;
        if self.state.state != LiveSurfaceState::Ended {
            self.state.error_message = None;
            self.state.state = LiveSurfaceState::Reconnecting;
            self.schedule_reconnect(cx);
        }
        cx.notify();
    }

    fn handle_stream_event(
        &mut self,
        event: LiveSurfaceStreamEvent,
        cur_stream_gen: u64,
        cur_conn_gen: u64,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        match event {
            LiveSurfaceStreamEvent::Connected => {
                self.state.connected = true;
                self.state.error_message = None;
            }
            LiveSurfaceStreamEvent::ServerMessage(msg) => {
                if matches!(
                    msg,
                    desk_protocol::live_surface::LiveSurfaceServerMessage::Ready(_)
                ) {
                    self.reconnect_attempts = 0;
                }
                let prev_can_control = self.state.can_control;
                let prev_holds_lease = self.state.holds_local_control_lease;
                let is_control_changed = matches!(
                    msg,
                    desk_protocol::live_surface::LiveSurfaceServerMessage::ControlChanged(_)
                );
                let effect = self.state.apply_server_event(msg);
                if effect.discard_frame {
                    self.clear_frame(cx);
                    self.clear_device_input_and_confirm(cx);
                } else if (prev_can_control && !self.state.can_control)
                    || (prev_holds_lease && !self.state.holds_local_control_lease)
                {
                    self.clear_device_input_and_confirm(cx);
                }
                if let Some(pending) = reconcile_pending_control_action(
                    &self.state,
                    &mut self.pending_control_action,
                    is_control_changed,
                ) {
                    match pending {
                        PendingMirrorAction::Key(key) => {
                            let input_id = self.next_input_id("key");
                            if let Some(input) = self.state.build_key_input(key, input_id)
                                && let Some(stream) = &self.stream
                            {
                                let _ = stream.send_input(input);
                            }
                        }
                        PendingMirrorAction::OpenTextInput => {
                            if self.state.actions.unicode_text {
                                self.text_field_open = true;
                                self.state.text_notice = None;
                            }
                        }
                    }
                }
                if effect.disconnect {
                    self.connect_abort = None;
                    self.stream_task = None;
                    self.reconnect_task = None;
                    self.stream_paused_for_hidden = false;
                    self.clear_device_input_and_confirm(cx);
                    if let Some(stream) = self.stream.take() {
                        stream.close();
                    }
                }
                if effect.surface_ended
                    && let Some(id) = self.state.active_surface_id.clone()
                {
                    let selected_next = self.state.remove_surface(&id);
                    if selected_next {
                        self.teardown_stream(cx);
                        if self.state.mode != LiveSurfacePanelMode::Hidden {
                            self.ensure_stream_connected(cx);
                        }
                    } else if self.state.active_surface_id.is_none()
                        && let Some(callback) = self.on_collapse.clone()
                    {
                        callback();
                    }
                }
            }
            LiveSurfaceStreamEvent::Frame { header, payload } => {
                if self.state.is_blocked_display()
                    || self.state.stream_reconnecting
                    || header.generation < self.state.generation
                {
                    if let Some(stream) = &self.stream {
                        let _ = stream.send_frame_ack(header.generation, header.frame_seq, Some(1));
                    }
                    self.state.dropped_frames = self.state.dropped_frames.saturating_add(1);
                    return;
                }
                self.decode_and_apply_frame(header, payload, cur_stream_gen, cur_conn_gen, cx);
            }
            LiveSurfaceStreamEvent::Closed { .. } => {
                self.handle_stream_lost(cx);
                return;
            }
            LiveSurfaceStreamEvent::Error(_) => {
                self.state.error_message = Some(
                    lang.text(
                        "실행 화면 스트림 연결이 불안정해요. 다시 연결해 주세요.",
                        "The live screen stream is unstable. Reconnect.",
                    )
                    .to_owned(),
                );
                self.clear_frame(cx);
                self.clear_device_input_and_confirm(cx);
                self.state.holds_local_control_lease = false;
                self.state.pending_claim_request = false;
            }
        }
        cx.notify();
    }

    fn decode_and_apply_frame(
        &mut self,
        header: LiveSurfaceFrameHeader,
        payload: Vec<u8>,
        cur_stream_gen: u64,
        cur_conn_gen: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let Some(surface_id) = self.state.active_surface_id.clone() else {
            return;
        };
        let (tx, rx) = async_channel::bounded(1);
        runtime.spawn_blocking(move || {
            let decoded = LiveSurfaceFrame::decode(header, &payload).ok();
            let _ = tx.send_blocking(decoded);
        });
        cx.spawn(async move |this, cx| {
            let Ok(maybe_frame) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |panel, cx| {
                if panel.stream_gen != cur_stream_gen
                    || panel.state.connection_generation != cur_conn_gen
                    || panel.state.active_surface_id.as_deref() != Some(&surface_id)
                {
                    if let Some(frame) = maybe_frame {
                        drop_frame_images(frame, cx);
                    }
                    return;
                }
                let Some(decoded) = maybe_frame else {
                    panel.state.dropped_frames = panel.state.dropped_frames.saturating_add(1);
                    if let Some(stream) = &panel.stream {
                        let _ = stream.send_frame_ack(header.generation, header.frame_seq, Some(1));
                    }
                    return;
                };
                if !panel.state.connected
                    || panel.state.is_blocked_display()
                    || panel.state.stream_reconnecting
                    || decoded.generation < panel.state.generation
                {
                    drop_frame_images(decoded, cx);
                    if let Some(stream) = &panel.stream {
                        let _ = stream.send_frame_ack(header.generation, header.frame_seq, Some(1));
                    }
                    return;
                }
                let dropped = panel.state.dropped_frames;
                panel.state.dropped_frames = 0;
                panel.state.generation = decoded.generation;
                panel.state.promote_live_on_frame();
                panel.clear_frame(cx);
                panel.frame = Some(decoded);
                panel.frame_surface_id = Some(surface_id);
                panel.frame_stream_gen = cur_stream_gen;
                panel.frame_conn_gen = cur_conn_gen;
                if let Some(stream) = &panel.stream {
                    let _ = stream.send_frame_ack(
                        header.generation,
                        header.frame_seq,
                        (dropped > 0).then_some(dropped),
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reconnect(&mut self, cx: &mut Context<Self>) {
        self.reconnect_attempts = 0;
        self.teardown_stream(cx);
        self.refresh_list(cx);
        self.ensure_stream_connected(cx);
        cx.notify();
    }

    fn select_surface(&mut self, surface_id: String, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.switch_menu_open = false;
        if self.state.select_surface(&surface_id) {
            self.reconnect_attempts = 0;
            self.capture_feedback = None;
            self.teardown_stream(cx);
            self.clear_device_input_and_confirm(cx);
            self.ensure_stream_connected(cx);
            cx.notify();
        }
    }

    pub(crate) fn request_delete_confirmation(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.switch_menu_open = false;
        if self.state.request_delete_confirmation() {
            cx.notify();
        }
    }

    pub(crate) fn cancel_delete_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.state.cancel_delete_confirmation() {
            cx.notify();
        }
    }

    pub(crate) fn delete_active_surface(&mut self, cx: &mut Context<Self>) {
        if self.deleting_surface_id.is_some() || !self.state.confirm_delete_matches_active() {
            return;
        }
        self.state.cancel_delete_confirmation();
        let Some(surface_id) = self.state.active_surface_id.clone() else {
            return;
        };
        let Some(req_sid) = self.state.session_id.clone() else {
            return;
        };
        let req_conn_gen = self.state.connection_generation;
        let Some((client, runtime)) = self.current_client() else {
            return;
        };
        self.deleting_surface_id = Some(surface_id.clone());
        let (tx, rx) = async_channel::bounded(1);
        let sid = surface_id.clone();
        runtime.spawn(async move {
            let res = client.delete_live_surface(&sid).await;
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |panel, cx| {
                if panel.deleting_surface_id.as_deref() == Some(&surface_id) {
                    panel.deleting_surface_id = None;
                }
                if panel.state.session_id.as_deref() != Some(&req_sid)
                    || panel.state.connection_generation != req_conn_gen
                {
                    return;
                }
                let result_ref = res.as_ref().map(|_| ());
                let (was_active, selected_next) = finish_surface_delete_outcome(
                    &mut panel.state,
                    &mut panel.list_gen,
                    &surface_id,
                    result_ref,
                );
                if res.is_ok() {
                    if panel.list_in_flight {
                        panel.list_in_flight = false;
                        panel.list_task = None;
                        panel.schedule_next_poll(cx);
                    }
                    if was_active {
                        panel.teardown_stream(cx);
                        if selected_next {
                            if panel.state.mode != LiveSurfacePanelMode::Hidden {
                                panel.ensure_stream_connected(cx);
                            }
                        } else if panel.state.active_surface_id.is_none()
                            && let Some(callback) = panel.on_collapse.clone()
                        {
                            callback();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_control(&mut self, cx: &mut Context<Self>) {
        if self.state.holds_local_control_lease {
            let epoch = self.state.control_epoch;
            self.state.holds_local_control_lease = false;
            self.state.pending_claim_request = false;
            self.clear_device_input_and_confirm(cx);
            if let Some(stream) = &self.stream {
                let _ = stream.release_control(epoch);
            }
        } else if self.state.can_claim_control() {
            let req_id = self.next_input_id("ctrl");
            let expected = Some(self.state.control_epoch);
            self.state.pending_claim_request = true;
            if let Some(stream) = &self.stream {
                let _ = stream.claim_control(&req_id, expected);
            }
        }
        cx.notify();
    }

    fn handle_canvas_pointer_down(
        &mut self,
        pos: Point<Pixels>,
        bounds: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        if !self.state.can_send_input() {
            self.drag_start = None;
            return;
        }
        self.drag_start = self.map_event_point(pos, bounds);
        cx.notify();
    }

    fn handle_canvas_pointer_up(
        &mut self,
        pos: Point<Pixels>,
        bounds: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(start) = self.drag_start.take() else {
            return;
        };
        let Some(end) = self.map_event_point(pos, bounds) else {
            return;
        };
        let swipe_id = self.next_input_id("swipe");
        let tap_id = self.next_input_id("tap");
        if let Some(input) = self.state.build_pointer_release_input(
            start,
            end,
            SWIPE_MIN_DISTANCE,
            SWIPE_DURATION_MS,
            swipe_id,
            tap_id,
        ) && let Some(stream) = &self.stream
        {
            let _ = stream.send_input(input);
        }
        cx.notify();
    }

    fn cancel_canvas_drag(&mut self) {
        self.drag_start = None;
    }

    fn handle_canvas_scroll(
        &mut self,
        pos: Point<Pixels>,
        bounds: Option<Bounds<Pixels>>,
        delta_x: f64,
        delta_y: f64,
        cx: &mut Context<Self>,
    ) {
        let Some(point) = self.map_event_point(pos, bounds) else {
            return;
        };
        let (delta_x, delta_y) =
            map_scroll_delta_with_rotation(delta_x, delta_y, self.state.is_active_rotated());
        let input_id = self.next_input_id("scroll");
        if let Some(input) = self
            .state
            .build_scroll_input(point, delta_x, delta_y, input_id)
            && let Some(stream) = &self.stream
        {
            let _ = stream.send_input(input);
        }
        cx.notify();
    }

    fn map_event_point(
        &self,
        pos: Point<Pixels>,
        bounds: Option<Bounds<Pixels>>,
    ) -> Option<LiveSurfaceNormalizedPoint> {
        let bounds = bounds?;
        let frame = self.frame.as_ref()?;
        let click_x = (pos.x - bounds.origin.x).to_f64();
        let click_y = (pos.y - bounds.origin.y).to_f64();
        map_bounds_point_to_normalized_with_rotation(
            click_x,
            click_y,
            bounds.size.width.to_f64(),
            bounds.size.height.to_f64(),
            f64::from(frame.width),
            f64::from(frame.height),
            self.state.is_active_rotated(),
        )
    }

    fn send_recents(&mut self, cx: &mut Context<Self>) {
        if !self.state.supports_recents() {
            return;
        }
        let input_id = self.next_input_id("recents");
        let start = LiveSurfaceNormalizedPoint { x: 0.5, y: 0.97 };
        let end = LiveSurfaceNormalizedPoint { x: 0.5, y: 0.55 };
        if let Some(input) = self
            .state
            .build_swipe_input(start, end, SWIPE_DURATION_MS, input_id)
            && let Some(stream) = &self.stream
        {
            let _ = stream.send_input(input);
        }
        cx.notify();
    }

    fn send_key(&mut self, key: LiveSurfaceKey, cx: &mut Context<Self>) {
        if !self.state.can_send_input() {
            if self.state.can_claim_control() {
                self.pending_control_action = Some(PendingMirrorAction::Key(key));
                self.claim_control_if_needed(cx);
            }
            return;
        }
        let input_id = self.next_input_id("key");
        if let Some(input) = self.state.build_key_input(key, input_id)
            && let Some(stream) = &self.stream
        {
            let _ = stream.send_input(input);
        }
        cx.notify();
    }

    fn claim_control_if_needed(&mut self, cx: &mut Context<Self>) {
        if self.state.holds_local_control_lease || self.state.pending_claim_request {
            return;
        }
        if self.state.can_claim_control() {
            let req_id = self.next_input_id("ctrl");
            let expected = Some(self.state.control_epoch);
            self.state.pending_claim_request = true;
            if let Some(stream) = &self.stream {
                let _ = stream.claim_control(&req_id, expected);
            }
            cx.notify();
        }
    }

    fn send_text_from_field(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let field = self.text_field.read(cx);
        let text = field.text().to_owned();
        let is_composing = field.is_composing();
        let input_id = self.next_input_id("txt");
        match self.state.build_text_input(&text, is_composing, input_id) {
            Ok(input) => {
                if let Some(stream) = &self.stream {
                    if stream.send_input(input).is_ok() {
                        self.state.text_notice = None;
                        self.text_field
                            .update(cx, |field, cx| field.set_text("", cx));
                    } else {
                        self.state.text_notice = Some(
                            lang.text(
                                "연결이 끊겨 입력을 보내지 못했어요.",
                                "The connection dropped, so the input was not sent.",
                            )
                            .to_owned(),
                        );
                    }
                }
            }
            Err(msg) => {
                self.state.text_notice = Some(msg.to_owned());
            }
        }
        cx.notify();
    }

    fn status_tone(&self) -> StatusTone {
        match self.state.state {
            LiveSurfaceState::Live => StatusTone::Done,
            LiveSurfaceState::Starting | LiveSurfaceState::Reconnecting => StatusTone::Running,
            LiveSurfaceState::Paused => StatusTone::Needs,
            LiveSurfaceState::Error => StatusTone::Failed,
            LiveSurfaceState::Ended | LiveSurfaceState::Unknown => StatusTone::Idle,
        }
    }

    fn device_pill_label(&self, lang: NaraDisplayLang) -> String {
        if self.state.surfaces.len() > 1 {
            lang_format!(
                lang,
                "기기 {}대 열림",
                "{} devices open",
                self.state.surfaces.len()
            )
        } else if let Some(active) = self.state.active_surface() {
            active.display_name.clone()
        } else {
            lang.text("기기 열림", "Device open").to_owned()
        }
    }

    pub fn floating_pill_parts(&self) -> Option<(&'static str, String, usize, StatusTone)> {
        let lang = self.display_lang;
        if !self.state.has_live_surface_capability() {
            return None;
        }
        let _active = self.state.active_surface()?;
        if self.state.mode == LiveSurfacePanelMode::RightPanel {
            return None;
        }
        let pill_id = if self.state.mode == LiveSurfacePanelMode::Hidden {
            "live-surface-reopen-chip"
        } else {
            "live-surface-floating-pill"
        };
        Some((
            pill_id,
            self.device_pill_label(lang),
            self.state.surfaces.len(),
            self.status_tone(),
        ))
    }

    pub fn render_pip(
        &self,
        collapsed: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let lang = self.display_lang;
        if !self.state.has_live_surface_capability() {
            return None;
        }
        let active = self.state.active_surface()?;
        if self.state.mode == LiveSurfacePanelMode::Hidden {
            let label = self.device_pill_label(lang);
            let dot_color = palette.tone_hex(self.status_tone());
            return Some(
                div()
                    .id("live-surface-reopen-chip")
                    .occlude()
                    .cursor_pointer()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.surface_card))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .shadow(palette.lift_2())
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(render_device_glyph(palette.text_secondary))
                    .child(
                        div()
                            .max_w(px(dim::legacy::D248))
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_primary))
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(
                        div()
                            .size(px(space::S1_5U))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reopen_pip(cx);
                    })),
            );
        }
        if self.state.mode != LiveSurfacePanelMode::Pip {
            return None;
        }
        let kind_label = surface_kind_label(active.kind, lang);
        let state_label = surface_state_label(self.state.state, lang);
        let title = active.display_name.clone();
        let tone = self.status_tone();

        if collapsed {
            return Some(
                div()
                    .id("live-surface-pip")
                    .occlude()
                    .w_full()
                    .h(px(crate::theme::nara_layout::PIP_COLLAPSED_HEIGHT_PX))
                    .px(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1U))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expand_to_right_panel(cx);
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .truncate()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child(kind_label),
                            ),
                    )
                    .child(status_pill(palette, "·", state_label, tone)),
            );
        }

        let preview = if self.state.can_render_frame()
            && let Some(frame) = &self.frame
        {
            div()
                .w_full()
                .h(px(dim::legacy::D140))
                .bg(rgb(palette.surface_sunk))
                .overflow_hidden()
                .child(frame.render_rotated(self.state.is_active_rotated(), |_| {}))
        } else {
            div()
                .w_full()
                .h(px(dim::legacy::D140))
                .bg(rgb(palette.surface_sunk))
                .flex()
                .items_center()
                .justify_center()
                .px(px(space::S2U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .text_center()
                .child(self.state.placeholder_text())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.menu_open || this.switch_menu_open {
                            this.menu_open = false;
                            this.switch_menu_open = false;
                            cx.notify();
                        }
                    }),
                )
        };

        let card = div()
            .id("live-surface-pip")
            .occlude()
            .w(px(dim::legacy::D248))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_card))
            .shadow(palette.lift_2())
            .child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .border_b_1()
                    .border_color(rgb(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.text_primary))
                                    .truncate()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child(kind_label),
                            ),
                    )
                    .child(status_pill(palette, "·", state_label, tone)),
            )
            .child(preview)
            .child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .border_t_1()
                    .border_color(rgb(palette.border_subtle))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1U))
                    .child(
                        small_action_button(
                            "live-surface-pip-expand",
                            lang.text("크게 보기", "Expand"),
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.expand_to_right_panel(cx);
                        })),
                    )
                    .child(
                        small_action_button(
                            "live-surface-pip-close",
                            lang.text("닫기", "Close"),
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss(cx);
                        })),
                    ),
            );
        Some(card)
    }

    pub fn render_right_panel(
        &mut self,
        palette: &'static ThemePalette,
        can_expand: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.display_lang;
        let active_title = self
            .state
            .active_surface()
            .map(|s| s.display_name.clone())
            .unwrap_or_else(|| lang.text("실시간 실행 화면", "Live screen").to_owned());
        let dot_color = palette.tone_hex(self.status_tone());
        let offline = self.state.is_offline_or_disconnected();
        let blocked = self.state.is_blocked_display();
        let remote_control_allowed =
            self.state.can_control && self.state.has_remote_control_capability();
        let can_operate = remote_control_allowed && !offline && !blocked;
        let can_keys = self.state.can_send_input();
        let is_controlling = self.state.holds_local_control_lease;
        let has_multiple_surfaces = self.state.surfaces.len() > 1;
        let status_text = if offline {
            surface_state_label(self.state.state, lang)
        } else if blocked {
            self.state.placeholder_text()
        } else if !remote_control_allowed {
            lang.text("보기 전용", "View only")
        } else if is_controlling {
            lang.text("내가 제어 중", "Controlling")
        } else if self.state.control_owner
            == desk_protocol::live_surface::LiveSurfaceControlOwnerKind::User
        {
            lang.text("다른 기기 제어 중", "Other device")
        } else {
            lang.text("AI 제어 중", "Agent controlling")
        };
        let control_label = if is_controlling {
            lang.text("제어 놓기", "Release control")
        } else if self.state.can_claim_control() {
            lang.text("제어 넘겨받기", "Take control")
        } else {
            lang.text("보기 전용", "View only")
        };
        let control_enabled = is_controlling || self.state.can_claim_control();
        let show_back = can_operate && self.state.supports_back_button();
        let show_home = can_operate && self.state.supports_home_button();
        let show_text = can_operate && self.state.actions.unicode_text;
        let show_capture = self.can_capture_active_frame();
        let has_nav_group = show_back || show_home;
        let has_tool_group = show_text || show_capture;
        let is_expanded = can_expand && self.state.expanded;

        let switcher = if has_multiple_surfaces {
            div()
                .id("live-surface-switcher")
                .min_w_0()
                .whitespace_nowrap()
                .max_w(px(dim::legacy::D248))
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)))
                .when(self.switch_menu_open, |el| el.bg(rgba(palette.sel)))
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu_open = false;
                    this.switch_menu_open = !this.switch_menu_open;
                    cx.notify();
                }))
                .child(render_device_glyph(palette.text_secondary))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .whitespace_nowrap()
                        .truncate()
                        .text_size(px(type_scale::BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(active_title),
                )
                .child(icon_svg(
                    IconName::ChevronDown,
                    space::S3U,
                    rgb(palette.text_tertiary).into(),
                ))
        } else {
            div()
                .id("live-surface-switcher")
                .min_w_0()
                .whitespace_nowrap()
                .max_w(px(dim::legacy::D248))
                .px(px(space::S1_5U))
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .child(render_device_glyph(palette.text_secondary))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .whitespace_nowrap()
                        .truncate()
                        .text_size(px(type_scale::BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child(active_title),
                )
        };

        let header = div()
            .id("live-surface-header")
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .border_b_1()
            .border_color(rgb(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(switcher)
            .child(
                div()
                    .id("live-surface-status")
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .size(px(space::S1_5U))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child(status_text),
                    ),
            )
            .child(
                icon_button("live-surface-close", IconName::Close, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
            );

        let switch_menu = (self.switch_menu_open && has_multiple_surfaces).then(|| {
            let mut menu = div()
                .id("live-surface-switch-menu")
                .occlude()
                .w(px(dim::legacy::D248))
                .max_w_full()
                .max_h(px(dim::legacy::D360))
                .min_h_0()
                .overflow_y_scroll()
                .p(px(space::S1_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .shadow(palette.lift_2())
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .px(px(space::S2U))
                        .pt(px(space::S1U))
                        .pb(px(space::S0_5U))
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_tertiary))
                        .child(lang.text("기기 목록", "Devices")),
                );
            let active_id = self.state.active_surface_id.clone();
            for surface in &self.state.surfaces {
                let is_active = active_id.as_deref() == Some(surface.surface_id.as_str());
                let sid = surface.surface_id.clone();
                let label = surface.display_name.clone();
                let item_id: SharedString = format!("live-surface-select-{sid}").into();
                menu = menu.child(
                    div()
                        .id(item_id)
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(if is_active {
                            rgba(palette.sel)
                        } else {
                            crate::theme::transparent()
                        })
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(palette.text_primary))
                                .child(label),
                        )
                        .when(is_active, |row| {
                            row.child(icon_svg(
                                IconName::Check,
                                space::S3U,
                                rgb(palette.text_primary).into(),
                            ))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_surface(sid.clone(), cx);
                        })),
                );
            }
            div()
                .absolute()
                .top(px(space::S8U + space::S3U))
                .left(px(space::S2U))
                .occlude()
                .child(menu)
        });

        let toolbar = div()
            .id("live-surface-toolbar-wrap")
            .w_full()
            .flex_shrink_0()
            .px(px(space::S3U))
            .py(px(space::S2_5U))
            .bg(rgb(palette.s1))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("live-surface-toolbar")
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::XL))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(rgba(palette.line))
                    .bg(rgb(palette.surface_card))
                    .shadow(palette.lift_1())
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S1U))
                    .when(show_back, |row| {
                        row.child(
                            icon_button("live-surface-key-back", IconName::ArrowLeft, palette)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.menu_open = false;
                                    this.send_key(LiveSurfaceKey::Back, cx);
                                })),
                        )
                    })
                    .when(show_home, |row| {
                        row.child(
                            icon_button("live-surface-key-home", IconName::Home, palette).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.menu_open = false;
                                    this.send_key(LiveSurfaceKey::Home, cx);
                                }),
                            ),
                        )
                    })
                    .when(has_nav_group && has_tool_group, |row| {
                        row.child(
                            div()
                                .mx(px(space::S1U))
                                .w(px(border::HAIRLINE))
                                .h(px(space::S4U))
                                .bg(rgba(palette.line)),
                        )
                    })
                    .when(show_text, |row| {
                        row.child(
                            icon_button("live-surface-text-toggle", IconName::Keyboard, palette)
                                .when(self.text_field_open, |el| el.bg(rgba(palette.sel)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.menu_open = false;
                                    if this.text_field_open {
                                        this.text_field_open = false;
                                        this.pending_control_action = None;
                                        this.state.text_notice = None;
                                    } else if this.state.can_send_input() {
                                        this.text_field_open = true;
                                        this.state.text_notice = None;
                                    } else if this.state.can_claim_control() {
                                        this.pending_control_action =
                                            Some(PendingMirrorAction::OpenTextInput);
                                        this.claim_control_if_needed(cx);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(show_capture, |row| {
                        row.child(
                            icon_button("live-surface-capture", IconName::Camera, palette)
                                .tooltip(crate::ui_components::build_room_hint_tooltip(
                                    lang.text("화면 캡처", "Capture screen"),
                                    palette,
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.menu_open = false;
                                    this.capture_active_frame(cx);
                                })),
                        )
                    })
                    .when(has_nav_group || has_tool_group, |row| {
                        row.child(
                            div()
                                .mx(px(space::S1U))
                                .w(px(border::HAIRLINE))
                                .h(px(space::S4U))
                                .bg(rgba(palette.line)),
                        )
                    })
                    .when(can_expand, |row| {
                        row.child(
                            icon_button(
                                "live-surface-expand",
                                if is_expanded {
                                    IconName::Minimize
                                } else {
                                    IconName::Maximize
                                },
                                palette,
                            )
                            .when(is_expanded, |el| el.bg(rgba(palette.sel)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu_open = false;
                                this.switch_menu_open = false;
                                this.state.toggle_expanded();
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        icon_button("live-surface-more", IconName::Dots, palette)
                            .when(self.menu_open, |el| el.bg(rgba(palette.sel)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.switch_menu_open = false;
                                this.menu_open = !this.menu_open;
                                cx.notify();
                            })),
                    ),
            );

        let more_menu = self.menu_open.then(|| {
            let mut menu = div()
                .id("live-surface-more-menu")
                .occlude()
                .w(px(dim::legacy::D248))
                .max_w_full()
                .max_h(px(dim::legacy::D360))
                .min_h_0()
                .overflow_y_scroll()
                .p(px(space::S1_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .shadow(palette.lift_2())
                .flex()
                .flex_col()
                .gap(px(space::S0_5U));

            if let Some(prev) = self.state.previous_surface().cloned() {
                let prev_id = prev.surface_id.clone();
                let back_label =
                    lang_format!(lang, "{}로 돌아가기", "Back to {}", prev.display_name);
                menu = menu.child(
                    div()
                        .id("live-surface-switch-back")
                        .w_full()
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_primary))
                        .child(back_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_surface(prev_id.clone(), cx);
                        })),
                );
            }

            menu = menu.child(
                menu_action_row(
                    "live-surface-reconnect",
                    lang.text("스트림 새로고침", "Refresh stream"),
                    None,
                    true,
                    false,
                    palette,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu_open = false;
                    this.reconnect(cx);
                })),
            );

            if can_operate {
                if self.state.supports_rotate() {
                    menu = menu.child(
                        menu_action_row(
                            "live-surface-rotate",
                            lang.text("화면 회전", "Rotate screen"),
                            self.state.is_active_rotated().then_some("90°"),
                            true,
                            false,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu_open = false;
                            this.state.toggle_active_rotation();
                            cx.notify();
                        })),
                    );
                }
                if self.state.supports_recents() {
                    menu = menu.child(
                        menu_action_row(
                            "live-surface-recents",
                            lang.text("최근 앱", "Recents"),
                            None,
                            can_keys,
                            false,
                            palette,
                        )
                        .when(can_keys, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.menu_open = false;
                                this.send_recents(cx);
                            }))
                        }),
                    );
                }
                menu = menu.child(
                    menu_action_row(
                        "live-surface-control-toggle",
                        control_label,
                        None,
                        control_enabled,
                        false,
                        palette,
                    )
                    .when(control_enabled, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.menu_open = false;
                            this.toggle_control(cx);
                        }))
                    }),
                );
                if self.state.actions.enter {
                    menu = menu.child(
                        menu_action_row(
                            "live-surface-key-enter",
                            lang.text("엔터", "Enter"),
                            None,
                            can_keys,
                            false,
                            palette,
                        )
                        .when(can_keys, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.menu_open = false;
                                this.send_key(LiveSurfaceKey::Enter, cx);
                            }))
                        }),
                    );
                }
            }

            let can_power_off =
                self.state.can_power_off_active() && self.deleting_surface_id.is_none();
            menu = menu
                .child(
                    div()
                        .my(px(space::S1U))
                        .h(px(border::HAIRLINE))
                        .w_full()
                        .bg(rgb(palette.border_subtle)),
                )
                .child(
                    menu_action_row(
                        "live-surface-collapse",
                        lang.text("PiP로 접기", "Collapse to PiP"),
                        None,
                        true,
                        false,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.collapse_to_pip(cx);
                    })),
                )
                .when(can_power_off, |m| {
                    m.child(
                        menu_action_row(
                            "live-surface-delete",
                            lang.text("실행 화면 종료", "End live screen"),
                            None,
                            true,
                            true,
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_delete_confirmation(cx);
                        })),
                    )
                });

            div()
                .absolute()
                .bottom(px(space::S8U + space::S3U))
                .right(px(space::S2U))
                .occlude()
                .child(menu)
        });

        let error_banner = self.state.error_message.as_ref().map(|msg| {
            div()
                .id("live-surface-error-banner")
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .bg(rgba(palette.refusal))
                .border_b_1()
                .border_color(rgb(palette.failed))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_primary))
                .child(msg.clone())
        });

        let capture_feedback_banner = self.capture_feedback.as_ref().map(|(msg, is_error)| {
            let (border_color, text_color) = if *is_error {
                (rgb(palette.failed), rgb(palette.failed))
            } else {
                (rgb(palette.border_subtle), rgb(palette.text_primary))
            };
            div()
                .id("live-surface-capture-notice")
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .bg(rgb(palette.s2))
                .border_b_1()
                .border_color(border_color)
                .text_size(px(type_scale::XS2))
                .text_color(text_color)
                .child(msg.clone())
        });

        let delete_confirm_bar = self.state.confirm_delete_matches_active().then(|| {
            let name = self
                .state
                .active_surface()
                .map(|s| s.display_name.clone())
                .unwrap_or_else(|| lang.text("이 기기", "this device").to_owned());
            let prompt = lang_format!(
                lang,
                "{name} 실행 화면을 종료할까요? 다른 기기와 대화는 유지돼요.",
                "End {name} live screen? Other devices and the conversation stay open."
            );
            div()
                .id("live-surface-delete-confirm-bar")
                .w_full()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .bg(rgb(palette.surface_card))
                .border_b_1()
                .border_color(rgb(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_primary))
                        .child(prompt),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(space::S1_5U))
                        .child(
                            small_action_button(
                                "live-surface-delete-cancel",
                                lang.text("취소", "Cancel"),
                                true,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_delete_confirmation(cx);
                            })),
                        )
                        .child(
                            div()
                                .id("live-surface-delete-confirm")
                                .px(px(space::S2U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::MD))
                                .border(px(crate::theme::border::HAIRLINE))
                                .border_color(rgb(palette.failed))
                                .bg(rgba(palette.refusal))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.failed))
                                .cursor_pointer()
                                .child(lang.text("종료 확인", "Confirm end"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.delete_active_surface(cx);
                                })),
                        ),
                )
        });

        let measured = Rc::new(Cell::new(None));
        let down_bounds = measured.clone();
        let up_bounds = measured.clone();
        let wheel_bounds = measured.clone();
        let viewport = if self.state.can_render_frame()
            && let Some(frame) = &self.frame
        {
            let observer = measured.clone();
            div()
                .id("live-surface-viewport")
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(rgb(palette.surface_sunk))
                .overflow_hidden()
                .when(self.state.can_send_input(), |el| el.cursor_pointer())
                .child(
                    frame.render_rotated(self.state.is_active_rotated(), move |bounds| {
                        observer.set(Some(bounds));
                    }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        if this.menu_open || this.switch_menu_open {
                            this.menu_open = false;
                            this.switch_menu_open = false;
                            this.cancel_canvas_drag();
                            cx.notify();
                            return;
                        }
                        this.handle_canvas_pointer_down(event.position, down_bounds.get(), cx);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                        this.handle_canvas_pointer_up(event.position, up_bounds.get(), cx);
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.cancel_canvas_drag();
                    }),
                )
                .on_scroll_wheel(
                    cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                        let delta_x = event.delta.pixel_delta(px(type_scale::LH_BODY)).x.to_f64();
                        let delta_y = event.delta.pixel_delta(px(type_scale::LH_BODY)).y.to_f64();
                        this.handle_canvas_scroll(
                            event.position,
                            wheel_bounds.get(),
                            -delta_x,
                            -delta_y,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
        } else {
            let placeholder_copy = if self.state.error_message.is_some() {
                ""
            } else {
                self.state.placeholder_text()
            };
            div()
                .id("live-surface-viewport-placeholder")
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(rgb(palette.surface_sunk))
                .flex()
                .items_center()
                .justify_center()
                .px(px(space::S3U))
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.text_secondary))
                .text_center()
                .child(placeholder_copy)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.menu_open || this.switch_menu_open {
                            this.menu_open = false;
                            this.switch_menu_open = false;
                            cx.notify();
                        }
                    }),
                )
        };

        let show_text_bar = remote_control_allowed
            && !self.state.is_offline_or_disconnected()
            && !self.state.is_blocked_display()
            && (self.text_field_open || self.state.text_notice.is_some());
        let text_bar = show_text_bar.then(|| {
            let can_send = self.state.can_send_input() && self.state.actions.unicode_text;
            let mut col = div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .border_t_1()
                .border_color(rgb(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .child(div().flex_1().min_w_0().child(self.text_field.clone()))
                        .child(
                            small_action_button(
                                "live-surface-send-text",
                                lang.text("입력", "Send"),
                                can_send,
                                palette,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_text_from_field(cx);
                            })),
                        ),
                );
            if let Some(notice) = &self.state.text_notice {
                col = col.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_secondary))
                        .child(notice.clone()),
                );
            }
            col
        });

        div()
            .id("live-surface-right-panel")
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.s1))
            .border_l_1()
            .border_color(rgb(palette.line))
            .child(header)
            .when_some(error_banner, |el, banner| el.child(banner))
            .when_some(capture_feedback_banner, |el, banner| el.child(banner))
            .when_some(delete_confirm_bar, |el, bar| el.child(bar))
            .child(viewport)
            .when_some(text_bar, |el, bar| el.child(bar))
            .child(toolbar)
            .when_some(switch_menu, |el, menu| el.child(menu))
            .when_some(more_menu, |el, menu| el.child(menu))
    }
}

pub(crate) fn render_device_glyph(color_hex: u32) -> Div {
    div()
        .w(px(space::S2_5U))
        .h(px(space::S3_5U))
        .flex_shrink_0()
        .rounded(px(radius::XS))
        .border(px(border::THICK))
        .border_color(rgb(color_hex))
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .pb(px(space::S0_5U))
        .child(
            div()
                .w(px(space::S1U))
                .h(px(border::HAIRLINE))
                .rounded_full()
                .bg(rgb(color_hex)),
        )
}

fn menu_action_row(
    id: &'static str,
    label: &'static str,
    hint: Option<&'static str>,
    enabled: bool,
    danger: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let text_color = if danger {
        rgb(palette.failed)
    } else if enabled {
        rgb(palette.text_primary)
    } else {
        rgb(palette.text_tertiary)
    };
    div()
        .id(id)
        .w_full()
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S1_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .when(enabled, |el| {
            el.cursor_pointer().hover(|s| s.bg(rgba(palette.hov)))
        })
        .when(!enabled, |el| el.opacity(opacity::DISABLED))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_color)
                .child(label),
        )
        .when_some(hint, |el, text| {
            el.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.text_tertiary))
                    .child(text),
            )
        })
}

enum StreamSignal {
    TicketFailed(desk_protocol::DeskError),
    ConnectFailed(desk_protocol::DeskError),
    Opened(Arc<Mutex<Option<LiveSurfaceStream>>>),
    Event(LiveSurfaceStreamEvent),
    ChannelEnded,
}

fn small_action_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::MD))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgb(palette.border_subtle))
        .bg(rgb(palette.surface_card))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.text_primary))
        .when(enabled, |el| el.cursor_pointer())
        .when(!enabled, |el| el.opacity(opacity::DISABLED))
        .child(label)
}

fn reconcile_pending_control_action(
    state: &LiveSurfaceViewState,
    pending: &mut Option<PendingMirrorAction>,
    is_control_changed: bool,
) -> Option<PendingMirrorAction> {
    if is_control_changed && state.holds_local_control_lease {
        return pending.take();
    }
    if !state.holds_local_control_lease && !state.pending_claim_request {
        *pending = None;
    }
    None
}

fn should_accept_list_response(
    current_list_gen: u64,
    req_gen: u64,
    current_session_id: Option<&str>,
    req_session_id: &str,
    current_conn_gen: u64,
    req_conn_gen: u64,
) -> bool {
    current_list_gen == req_gen
        && current_session_id == Some(req_session_id)
        && current_conn_gen == req_conn_gen
}

fn finish_surface_delete_outcome(
    state: &mut LiveSurfaceViewState,
    list_gen: &mut u64,
    surface_id: &str,
    result: Result<(), &desk_protocol::DeskError>,
) -> (bool, bool) {
    match result {
        Ok(()) => {
            *list_gen = list_gen.wrapping_add(1);
            let was_active = state.active_surface_id.as_deref() == Some(surface_id);
            let selected_next = state.remove_surface(surface_id);
            (was_active, selected_next)
        }
        Err(err) => {
            state.apply_api_error(err);
            (false, false)
        }
    }
}

fn icon_button(id: &'static str, icon: IconName, palette: &'static ThemePalette) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(space::S7U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgba(palette.hov)))
        .child(icon_svg(
            icon,
            space::S3_5U,
            rgb(palette.text_secondary).into(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::live_surface::{
        CAP_LIVE_ANDROID, CAP_LIVE_REMOTE_CONTROL, CAP_LIVE_SURFACE, LiveSurfaceActionCapabilities,
        LiveSurfaceControlOwnerKind, LiveSurfaceKind, LiveSurfaceListResponse, LiveSurfaceSummary,
    };
    use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityState, DeskError};
    use std::collections::BTreeMap;

    fn sample_caps() -> Capabilities {
        let mut items = BTreeMap::new();
        for key in [CAP_LIVE_SURFACE, CAP_LIVE_ANDROID, CAP_LIVE_REMOTE_CONTROL] {
            items.insert(key.to_owned(), CapabilityState::Available);
        }
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }

    fn sample_surface(id: &str) -> LiveSurfaceSummary {
        LiveSurfaceSummary {
            surface_id: id.to_owned(),
            session_id: "sess-1".to_owned(),
            kind: LiveSurfaceKind::Android,
            state: LiveSurfaceState::Live,
            display_name: id.to_owned(),
            subtitle: None,
            actions: LiveSurfaceActionCapabilities::default(),
            control_epoch: 1,
            control_owner: LiveSurfaceControlOwnerKind::None,
            control_owner_label: None,
            can_control: true,
            geometry: None,
            last_frame_at: None,
            active_viewers: 1,
            generation: 1,
            reason_code: None,
            message: None,
        }
    }

    #[test]
    fn delete_race_keeps_active_on_403_and_blocks_stale_list_resurrection_on_success() {
        let mut state = LiveSurfaceViewState {
            capabilities: Some(sample_caps()),
            ..LiveSurfaceViewState::default()
        };
        state.reset_for_session(Some("sess-1".to_owned()), 7);
        let mut list_gen = 3_u64;
        let in_flight_req_gen = list_gen;

        let both = LiveSurfaceListResponse {
            surfaces: vec![sample_surface("s1"), sample_surface("s2")],
            mobile_single_surface_enforced: true,
        };
        assert!(should_accept_list_response(
            list_gen,
            in_flight_req_gen,
            state.session_id.as_deref(),
            "sess-1",
            state.connection_generation,
            7,
        ));
        state.apply_surface_list("sess-1", 7, both.clone());
        state.connected = true;
        assert_eq!(state.active_surface_id.as_deref(), Some("s1"));
        assert_eq!(state.surfaces.len(), 2);

        let forbidden = DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"forbidden","message":"forbidden"}}"#.to_owned(),
        };
        let (was_active, selected_next) =
            finish_surface_delete_outcome(&mut state, &mut list_gen, "s1", Err(&forbidden));
        assert!(!was_active);
        assert!(!selected_next);
        assert_eq!(list_gen, 3);
        assert_eq!(state.active_surface_id.as_deref(), Some("s1"));
        assert_eq!(state.surfaces.len(), 2);
        assert!(state.connected);
        assert!(state.error_message.is_some());

        let (was_active, selected_next) =
            finish_surface_delete_outcome(&mut state, &mut list_gen, "s1", Ok(()));
        assert!(was_active);
        assert!(selected_next);
        assert_eq!(list_gen, 4);
        assert_eq!(state.active_surface_id.as_deref(), Some("s2"));
        assert_eq!(state.surfaces.len(), 1);
        assert!(!should_accept_list_response(
            list_gen,
            in_flight_req_gen,
            state.session_id.as_deref(),
            "sess-1",
            state.connection_generation,
            7,
        ));

        state.apply_surface_list(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![],
                mobile_single_surface_enforced: true,
            },
        );
        assert!(state.surfaces.is_empty());
        assert!(state.active_surface_id.is_none());
    }

    #[test]
    fn in_flight_delete_preserves_only_active_target_and_keeps_revocations_immediate() {
        let mut state = LiveSurfaceViewState {
            capabilities: Some(sample_caps()),
            ..LiveSurfaceViewState::default()
        };
        state.reset_for_session(Some("sess-1".to_owned()), 7);
        state.apply_surface_list(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![sample_surface("s1")],
                mobile_single_surface_enforced: true,
            },
        );
        state.expand_to_right_panel();
        state.connected = true;
        state.control_owner = LiveSurfaceControlOwnerKind::User;
        state.holds_local_control_lease = true;

        let mut list_gen = 3_u64;
        assert!(!state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        ));
        assert_eq!(state.active_surface_id.as_deref(), Some("s1"));
        assert_eq!(state.mode, LiveSurfacePanelMode::RightPanel);
        assert!(state.connected);
        assert_eq!(state.control_owner, LiveSurfaceControlOwnerKind::User);
        assert!(state.holds_local_control_lease);

        let forbidden = DeskError::HttpStatus {
            status: 403,
            message: r#"{"error":{"code":"forbidden","message":"forbidden"}}"#.to_owned(),
        };
        finish_surface_delete_outcome(&mut state, &mut list_gen, "s1", Err(&forbidden));
        assert_eq!(state.active_surface_id.as_deref(), Some("s1"));
        assert!(state.holds_local_control_lease);
        assert!(state.error_message.is_some());

        let mut updated_s2 = sample_surface("s2");
        updated_s2.display_name = "Device s2 updated".to_owned();
        state.surfaces.push(sample_surface("s2"));
        assert!(!state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![updated_s2.clone()],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        ));
        assert_eq!(state.active_surface_id.as_deref(), Some("s1"));
        assert_eq!(state.surfaces[1].display_name, "Device s2 updated");

        let mut revoked_s1 = sample_surface("s1");
        revoked_s1.can_control = false;
        state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![revoked_s1, updated_s2.clone()],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        );
        assert!(!state.can_control);
        assert!(!state.holds_local_control_lease);

        let mut unknown_s1 = sample_surface("s1");
        unknown_s1.kind = LiveSurfaceKind::Unknown;
        assert!(state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![unknown_s1, updated_s2],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        ));
        assert_eq!(state.active_surface_id.as_deref(), Some("s2"));
        assert_eq!(state.surfaces.len(), 1);

        let mut caps_no_android = BTreeMap::new();
        caps_no_android.insert(CAP_LIVE_SURFACE.to_owned(), CapabilityState::Available);
        state.capabilities = Some(Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: caps_no_android,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        });
        assert!(state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![],
                mobile_single_surface_enforced: true,
            },
            Some("s2"),
        ));
        assert!(state.active_surface_id.is_none());
        assert_eq!(state.mode, LiveSurfacePanelMode::Hidden);
    }

    #[test]
    fn switching_device_during_in_flight_delete_does_not_revert_to_deleting_surface() {
        let mut state = LiveSurfaceViewState {
            capabilities: Some(sample_caps()),
            ..LiveSurfaceViewState::default()
        };
        state.reset_for_session(Some("sess-1".to_owned()), 7);
        state.apply_surface_list(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![sample_surface("s1"), sample_surface("s2")],
                mobile_single_surface_enforced: true,
            },
        );
        state.expand_to_right_panel();
        assert!(state.select_surface("s2"));
        state.connected = true;
        state.control_owner = LiveSurfaceControlOwnerKind::User;
        state.holds_local_control_lease = true;

        let mut list_gen = 5_u64;
        let req_gen = list_gen;
        let mut s2 = sample_surface("s2");
        s2.control_owner = LiveSurfaceControlOwnerKind::User;
        assert!(!state.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![s2],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        ));
        assert_eq!(state.active_surface_id.as_deref(), Some("s2"));
        assert!(state.connected);
        assert!(state.holds_local_control_lease);
        assert_eq!(state.surfaces.len(), 1);

        let mut empty_case = state.clone();
        assert!(empty_case.apply_surface_list_preserving(
            "sess-1",
            7,
            LiveSurfaceListResponse {
                surfaces: vec![],
                mobile_single_surface_enforced: true,
            },
            Some("s1"),
        ));
        assert!(empty_case.active_surface_id.is_none());
        assert_eq!(empty_case.mode, LiveSurfacePanelMode::Hidden);
        assert!(empty_case.surfaces.is_empty());

        let (was_active, selected_next) =
            finish_surface_delete_outcome(&mut state, &mut list_gen, "s1", Ok(()));
        assert!(!was_active);
        assert!(!selected_next);
        assert_eq!(state.active_surface_id.as_deref(), Some("s2"));
        assert!(state.connected);
        assert!(state.holds_local_control_lease);
        assert!(!should_accept_list_response(
            list_gen,
            req_gen,
            state.session_id.as_deref(),
            "sess-1",
            state.connection_generation,
            7,
        ));
    }

    #[test]
    fn stale_control_epoch_error_clears_pending_action_before_later_manual_claim() {
        use desk_protocol::live_surface::{
            ControlEpochEvent, ErrorEvent, LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH,
            LiveSurfaceServerMessage,
        };
        let mut state = LiveSurfaceViewState {
            capabilities: Some(sample_caps()),
            connected: true,
            state: LiveSurfaceState::Live,
            kind: LiveSurfaceKind::Android,
            can_control: true,
            control_epoch: 2,
            control_owner: LiveSurfaceControlOwnerKind::Agent,
            pending_claim_request: true,
            ..LiveSurfaceViewState::default()
        };
        let mut pending = Some(PendingMirrorAction::Key(LiveSurfaceKey::Home));

        let err = LiveSurfaceServerMessage::Error(ErrorEvent {
            code: LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH.to_owned(),
            message: "stale".to_owned(),
            retryable: Some(false),
            control_epoch: Some(3),
            input_id: None,
        });
        let is_ctrl = matches!(err, LiveSurfaceServerMessage::ControlChanged(_));
        state.apply_server_event(err);
        assert!(reconcile_pending_control_action(&state, &mut pending, is_ctrl).is_none());
        assert!(pending.is_none());

        state.pending_claim_request = true;
        let granted = LiveSurfaceServerMessage::ControlChanged(ControlEpochEvent {
            surface_id: "s1".to_owned(),
            control_epoch: 4,
            control_owner: LiveSurfaceControlOwnerKind::User,
            control_owner_label: Some("You".to_owned()),
            can_control: true,
            previous_epoch: Some(3),
            reason_code: None,
        });
        let is_ctrl = matches!(granted, LiveSurfaceServerMessage::ControlChanged(_));
        state.apply_server_event(granted);
        assert!(state.holds_local_control_lease);
        assert!(reconcile_pending_control_action(&state, &mut pending, is_ctrl).is_none());
    }

    #[test]
    fn paused_state_clears_pending_claim_and_action_for_normal_and_locked_pause() {
        use desk_protocol::live_surface::{
            ControlEpochEvent, LIVE_SURFACE_ERROR_DEVICE_LOCKED, LiveSurfaceServerMessage,
            SurfaceStateEvent,
        };
        for reason in [None, Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED.to_owned())] {
            let mut state = LiveSurfaceViewState {
                capabilities: Some(sample_caps()),
                connected: true,
                state: LiveSurfaceState::Live,
                kind: LiveSurfaceKind::Android,
                can_control: true,
                control_epoch: 2,
                control_owner: LiveSurfaceControlOwnerKind::Agent,
                pending_claim_request: true,
                ..LiveSurfaceViewState::default()
            };
            let mut pending = Some(PendingMirrorAction::Key(LiveSurfaceKey::Back));

            let paused = LiveSurfaceServerMessage::State(SurfaceStateEvent {
                surface_id: "s1".to_owned(),
                state: LiveSurfaceState::Paused,
                generation: 2,
                pause_reason: None,
                reason_code: reason,
                message: None,
                last_frame_at: None,
            });
            let is_ctrl = matches!(paused, LiveSurfaceServerMessage::ControlChanged(_));
            state.apply_server_event(paused);
            assert!(!state.pending_claim_request);
            assert!(reconcile_pending_control_action(&state, &mut pending, is_ctrl).is_none());
            assert!(pending.is_none());

            let resumed = LiveSurfaceServerMessage::State(SurfaceStateEvent {
                surface_id: "s1".to_owned(),
                state: LiveSurfaceState::Live,
                generation: 3,
                pause_reason: None,
                reason_code: None,
                message: None,
                last_frame_at: None,
            });
            state.apply_server_event(resumed);
            assert!(!state.pending_claim_request);
            assert!(state.can_claim_control());

            state.pending_claim_request = true;
            let granted = LiveSurfaceServerMessage::ControlChanged(ControlEpochEvent {
                surface_id: "s1".to_owned(),
                control_epoch: 3,
                control_owner: LiveSurfaceControlOwnerKind::User,
                control_owner_label: Some("You".to_owned()),
                can_control: true,
                previous_epoch: Some(2),
                reason_code: None,
            });
            let is_ctrl = matches!(granted, LiveSurfaceServerMessage::ControlChanged(_));
            state.apply_server_event(granted);
            assert!(state.holds_local_control_lease);
            assert!(reconcile_pending_control_action(&state, &mut pending, is_ctrl).is_none());
        }
    }

    #[test]
    fn capture_guard_rejects_stale_blocked_and_reconfigured_frames() {
        use desk_protocol::live_surface::LIVE_SURFACE_ERROR_SENSITIVE_SCREEN;

        let mut state = LiveSurfaceViewState {
            capabilities: Some(sample_caps()),
            ..LiveSurfaceViewState::default()
        };
        state.reset_for_session(Some("sess-1".to_owned()), 3);
        state.apply_surface_list(
            "sess-1",
            3,
            LiveSurfaceListResponse {
                surfaces: vec![sample_surface("s1"), sample_surface("s2")],
                mobile_single_surface_enforced: true,
            },
        );
        state.connected = true;
        state.generation = 5;

        let guard = validate_capture_start(&state, 9, Some("s1"), 9, 3, Some(5))
            .expect("matching live frame should be capturable");
        assert!(can_complete_capture(&guard, &state, 9));

        assert!(validate_capture_start(&state, 9, Some("s1"), 9, 3, Some(4)).is_none());
        assert!(validate_capture_start(&state, 9, Some("s2"), 9, 3, Some(5)).is_none());
        assert!(validate_capture_start(&state, 10, Some("s1"), 9, 3, Some(5)).is_none());
        assert!(validate_capture_start(&state, 9, Some("s1"), 9, 2, Some(5)).is_none());
        assert!(validate_capture_start(&state, 9, Some("s1"), 9, 3, None).is_none());

        state.generation = 6;
        assert!(!can_complete_capture(&guard, &state, 9));

        state.generation = 5;
        state.reason_code = Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN.to_owned());
        assert!(validate_capture_start(&state, 9, Some("s1"), 9, 3, Some(5)).is_none());
        assert!(!can_complete_capture(&guard, &state, 9));

        state.reason_code = None;
        state.can_control = false;
        assert!(validate_capture_start(&state, 9, Some("s1"), 9, 3, Some(5)).is_none());
        assert!(!can_complete_capture(&guard, &state, 9));

        state.can_control = true;
        state.connected = false;
        assert!(!can_complete_capture(&guard, &state, 9));
    }
}
