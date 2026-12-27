use desk_protocol::DeskError;
use desk_protocol::live_surface::{
    ControlInput, LIVE_SURFACE_ERROR_CONTROL_NOT_HELD, LIVE_SURFACE_ERROR_DEVICE_LOCKED,
    LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
    LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH, LIVE_SURFACE_MAX_TEXT_BYTES,
    LiveSurfaceActionCapabilities, LiveSurfaceControlOwnerKind, LiveSurfaceGeometry,
    LiveSurfaceInputAction, LiveSurfaceKey, LiveSurfaceKind, LiveSurfaceListResponse,
    LiveSurfaceNormalizedPoint, LiveSurfaceServerMessage, LiveSurfaceState, LiveSurfaceSummary,
    live_surface_error_message_ko, sanitize_live_surface_message,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LiveSurfacePanelMode {
    #[default]
    Hidden,
    Pip,
    RightPanel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServerEventEffect {
    pub discard_frame: bool,
    pub disconnect: bool,
    pub surface_ended: bool,
}

#[derive(Debug, Clone)]
pub struct LiveSurfaceViewState {
    pub session_id: Option<String>,
    pub surfaces: Vec<LiveSurfaceSummary>,
    pub mobile_single_surface_enforced: bool,
    pub active_surface_id: Option<String>,
    pub mode: LiveSurfacePanelMode,
    pub dismissed: bool,
    pub connected: bool,
    pub state: LiveSurfaceState,
    pub kind: LiveSurfaceKind,
    pub generation: u64,
    pub control_epoch: u64,
    pub control_owner: LiveSurfaceControlOwnerKind,
    pub control_owner_label: Option<String>,
    pub can_control: bool,
    pub holds_local_control_lease: bool,
    pub pending_claim_request: bool,
    pub actions: LiveSurfaceActionCapabilities,
    pub geometry: Option<LiveSurfaceGeometry>,
    pub last_frame_at: Option<String>,
    pub reason_code: Option<String>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    pub last_error_code: Option<String>,
    pub text_notice: Option<String>,
    pub in_flight_frame: Option<(u64, u64)>,
    pub dropped_frames: u32,
}

impl Default for LiveSurfaceViewState {
    fn default() -> Self {
        Self {
            session_id: None,
            surfaces: Vec::new(),
            mobile_single_surface_enforced: true,
            active_surface_id: None,
            mode: LiveSurfacePanelMode::Hidden,
            dismissed: false,
            connected: false,
            state: LiveSurfaceState::Starting,
            kind: LiveSurfaceKind::Unknown,
            generation: 0,
            control_epoch: 0,
            control_owner: LiveSurfaceControlOwnerKind::None,
            control_owner_label: None,
            can_control: false,
            holds_local_control_lease: false,
            pending_claim_request: false,
            actions: LiveSurfaceActionCapabilities::default(),
            geometry: None,
            last_frame_at: None,
            reason_code: None,
            status_message: None,
            error_message: None,
            last_error_code: None,
            text_notice: None,
            in_flight_frame: None,
            dropped_frames: 0,
        }
    }
}

impl LiveSurfaceViewState {
    pub fn reset_for_session(&mut self, next_session_id: Option<String>) {
        *self = Self {
            session_id: next_session_id,
            ..Self::default()
        };
    }

    pub fn active_surface(&self) -> Option<&LiveSurfaceSummary> {
        let id = self.active_surface_id.as_deref()?;
        self.surfaces.iter().find(|s| s.surface_id == id)
    }

    pub fn apply_surface_list(&mut self, session_id: &str, list: LiveSurfaceListResponse) -> bool {
        if self.session_id.as_deref() != Some(session_id) {
            return false;
        }
        let prev_active = self.active_surface_id.clone();
        self.mobile_single_surface_enforced = list.mobile_single_surface_enforced;
        self.surfaces = list.surfaces;
        if self.surfaces.is_empty() {
            self.active_surface_id = None;
            self.mode = LiveSurfacePanelMode::Hidden;
            self.reset_stream_fields();
            return prev_active.is_some();
        }
        let still_exists = prev_active
            .as_deref()
            .is_some_and(|id| self.surfaces.iter().any(|s| s.surface_id == id));
        if !still_exists {
            self.active_surface_id = Some(self.surfaces[0].surface_id.clone());
            self.seed_from_active_summary();
        }
        if self.mode == LiveSurfacePanelMode::Hidden && !self.dismissed {
            self.mode = LiveSurfacePanelMode::Pip;
        }
        prev_active != self.active_surface_id
    }

    fn seed_from_active_summary(&mut self) {
        self.reset_stream_fields();
        if let Some(summary) = self.active_surface().cloned() {
            self.kind = summary.kind;
            self.state = summary.state;
            self.generation = summary.generation;
            self.control_epoch = summary.control_epoch;
            self.control_owner = summary.control_owner;
            self.control_owner_label = summary.control_owner_label;
            self.can_control = summary.can_control;
            self.actions = summary.actions;
            self.geometry = summary.geometry;
            self.last_frame_at = summary.last_frame_at;
            self.reason_code = summary.reason_code;
            self.status_message = summary.message.map(|m| sanitize_live_surface_message(&m));
        }
    }

    pub fn reset_stream_fields(&mut self) {
        self.connected = false;
        self.state = LiveSurfaceState::Starting;
        self.kind = LiveSurfaceKind::Unknown;
        self.generation = 0;
        self.control_epoch = 0;
        self.control_owner = LiveSurfaceControlOwnerKind::None;
        self.control_owner_label = None;
        self.can_control = false;
        self.holds_local_control_lease = false;
        self.pending_claim_request = false;
        self.actions = LiveSurfaceActionCapabilities::default();
        self.geometry = None;
        self.last_frame_at = None;
        self.reason_code = None;
        self.status_message = None;
        self.text_notice = None;
        self.in_flight_frame = None;
        self.dropped_frames = 0;
    }

    pub fn select_surface(&mut self, surface_id: &str) -> bool {
        if self.active_surface_id.as_deref() == Some(surface_id) {
            return false;
        }
        if !self.surfaces.iter().any(|s| s.surface_id == surface_id) {
            return false;
        }
        self.active_surface_id = Some(surface_id.to_owned());
        self.error_message = None;
        self.last_error_code = None;
        self.seed_from_active_summary();
        true
    }

    pub fn open_pip(&mut self) {
        if self.active_surface_id.is_some() {
            self.dismissed = false;
            self.mode = LiveSurfacePanelMode::Pip;
        }
    }

    pub fn expand_to_right_panel(&mut self) {
        if self.active_surface_id.is_some() {
            self.dismissed = false;
            self.mode = LiveSurfacePanelMode::RightPanel;
        }
    }

    pub fn collapse_to_pip(&mut self) {
        if self.active_surface_id.is_some() {
            self.mode = LiveSurfacePanelMode::Pip;
        } else {
            self.mode = LiveSurfacePanelMode::Hidden;
        }
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
        self.mode = LiveSurfacePanelMode::Hidden;
        self.holds_local_control_lease = false;
        self.pending_claim_request = false;
        self.in_flight_frame = None;
        self.dropped_frames = 0;
    }

    pub fn remove_surface(&mut self, surface_id: &str) {
        self.surfaces.retain(|s| s.surface_id != surface_id);
        if self.active_surface_id.as_deref() == Some(surface_id) {
            self.active_surface_id = self.surfaces.first().map(|s| s.surface_id.clone());
            if self.active_surface_id.is_some() {
                self.seed_from_active_summary();
            } else {
                self.mode = LiveSurfacePanelMode::Hidden;
                self.reset_stream_fields();
            }
        }
    }

    pub fn apply_api_error(&mut self, err: &DeskError) {
        self.last_error_code = err.api_error_code();
        self.error_message = Some(live_surface_error_message_ko(err));
    }

    pub fn apply_server_event(&mut self, event: LiveSurfaceServerMessage) -> ServerEventEffect {
        let mut effect = ServerEventEffect::default();
        match event {
            LiveSurfaceServerMessage::Ready(ev) => {
                self.connected = true;
                self.pending_claim_request = false;
                self.holds_local_control_lease = false;
                self.kind = ev.kind;
                self.state = ev.state;
                self.generation = ev.generation;
                self.control_epoch = ev.control_epoch;
                self.control_owner = ev.control_owner;
                self.can_control = ev.can_control;
                self.actions = ev.actions;
                if ev.geometry.is_some() {
                    self.geometry = ev.geometry;
                }
                self.error_message = None;
                self.last_error_code = None;
            }
            LiveSurfaceServerMessage::State(ev) => {
                self.state = ev.state;
                self.generation = ev.generation;
                if ev.last_frame_at.is_some() {
                    self.last_frame_at = ev.last_frame_at;
                }
                let next_reason = ev.reason_code.or_else(|| {
                    ev.pause_reason
                        .map(|r| format!("{r:?}").to_ascii_lowercase())
                });
                self.reason_code = next_reason;
                self.status_message = ev.message.map(|m| sanitize_live_surface_message(&m));
                if self.is_blocked_display() || ev.state == LiveSurfaceState::Ended {
                    self.in_flight_frame = None;
                    self.dropped_frames = 0;
                    effect.discard_frame = true;
                }
                if ev.state == LiveSurfaceState::Ended {
                    self.connected = false;
                    self.holds_local_control_lease = false;
                    self.pending_claim_request = false;
                    effect.disconnect = true;
                    effect.surface_ended = true;
                }
            }
            LiveSurfaceServerMessage::ControlChanged(ev) => {
                let keep_lease = ev.can_control
                    && ev.control_owner == LiveSurfaceControlOwnerKind::User
                    && ev.control_epoch == self.control_epoch
                    && self.holds_local_control_lease;
                let granted = ev.can_control
                    && ev.control_owner == LiveSurfaceControlOwnerKind::User
                    && (self.pending_claim_request || keep_lease);
                self.pending_claim_request = false;
                self.control_epoch = ev.control_epoch;
                self.control_owner = ev.control_owner;
                self.control_owner_label = ev.control_owner_label;
                self.can_control = ev.can_control;
                self.holds_local_control_lease = granted;
            }
            LiveSurfaceServerMessage::Geometry(ev) => {
                self.generation = ev.generation;
                self.geometry = Some(ev.geometry);
            }
            LiveSurfaceServerMessage::InputAck(ev) => {
                self.control_epoch = ev.control_epoch;
                if ev.accepted {
                    self.text_notice = None;
                } else {
                    self.last_error_code = ev.reason_code.clone();
                    self.text_notice = Some("입력이 적용되지 않았어요.".to_owned());
                }
            }
            LiveSurfaceServerMessage::Error(ev) => {
                self.pending_claim_request = false;
                let safe_msg = sanitize_live_surface_message(&ev.message);
                self.last_error_code = Some(ev.code.clone());
                if let Some(epoch) = ev.control_epoch {
                    self.control_epoch = epoch;
                }
                if matches!(
                    ev.code.as_str(),
                    LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH | LIVE_SURFACE_ERROR_CONTROL_NOT_HELD
                ) {
                    self.holds_local_control_lease = false;
                    self.error_message =
                        Some("제어권이 변경되었어요. 다시 넘겨받은 뒤 조작해 주세요.".to_owned());
                } else if ev.code == LIVE_SURFACE_ERROR_FORBIDDEN
                    || ev.code == "unauthorized"
                    || ev.code == "session_revoked"
                {
                    self.connected = false;
                    self.can_control = false;
                    self.holds_local_control_lease = false;
                    self.state = LiveSurfaceState::Ended;
                    self.error_message =
                        Some("이 세션에서는 실시간 실행 화면을 조작할 권한이 없어요.".to_owned());
                    effect.discard_frame = true;
                    effect.disconnect = true;
                } else if is_blocked_reason_code(Some(&ev.code)) {
                    self.reason_code = Some(ev.code);
                    self.in_flight_frame = None;
                    self.error_message =
                        Some(blocked_reason_message_ko(self.reason_code.as_deref()).to_owned());
                    effect.discard_frame = true;
                } else {
                    self.error_message = if safe_msg.is_empty() {
                        Some("실행 화면 오류가 발생했어요.".to_owned())
                    } else {
                        Some(safe_msg)
                    };
                }
            }
            LiveSurfaceServerMessage::Ended(ev) => {
                self.connected = false;
                self.state = LiveSurfaceState::Ended;
                self.generation = ev.generation;
                self.holds_local_control_lease = false;
                self.pending_claim_request = false;
                self.reason_code = ev.reason_code;
                self.status_message = ev.message.map(|m| sanitize_live_surface_message(&m));
                self.in_flight_frame = None;
                self.dropped_frames = 0;
                effect.discard_frame = true;
                effect.disconnect = true;
                effect.surface_ended = true;
            }
            LiveSurfaceServerMessage::Unknown => {}
        }
        effect
    }

    pub fn is_blocked_display(&self) -> bool {
        is_blocked_reason_code(self.reason_code.as_deref())
    }

    pub fn can_claim_control(&self) -> bool {
        self.connected
            && self.can_control
            && !self.is_blocked_display()
            && !matches!(
                self.state,
                LiveSurfaceState::Ended | LiveSurfaceState::Error | LiveSurfaceState::Reconnecting
            )
    }

    pub fn can_send_input(&self) -> bool {
        self.connected
            && self.can_control
            && self.control_owner == LiveSurfaceControlOwnerKind::User
            && self.holds_local_control_lease
            && self.state == LiveSurfaceState::Live
            && !self.is_blocked_display()
    }

    pub fn supports_back_button(&self) -> bool {
        self.actions.back && self.kind.supports_back_button()
    }

    pub fn build_tap_input(
        &self,
        point: LiveSurfaceNormalizedPoint,
        input_id: String,
    ) -> Option<ControlInput> {
        if !self.can_send_input() || !self.actions.tap {
            return None;
        }
        let clamped = clamp_normalized_point(point.x, point.y)?;
        let input = ControlInput {
            input_id,
            control_epoch: Some(self.control_epoch),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Tap { point: clamped },
        };
        input.validate().ok().map(|()| input)
    }

    pub fn build_scroll_input(
        &self,
        point: LiveSurfaceNormalizedPoint,
        delta_x: f64,
        delta_y: f64,
        input_id: String,
    ) -> Option<ControlInput> {
        if !self.can_send_input() || !delta_x.is_finite() || !delta_y.is_finite() {
            return None;
        }
        if delta_x == 0.0 && delta_y == 0.0 {
            return None;
        }
        let clamped = clamp_normalized_point(point.x, point.y)?;
        let input = ControlInput {
            input_id,
            control_epoch: Some(self.control_epoch),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Scroll {
                point: clamped,
                delta_x,
                delta_y,
            },
        };
        input.validate().ok().map(|()| input)
    }

    pub fn build_text_input(
        &self,
        text: &str,
        is_composing: bool,
        input_id: String,
    ) -> Result<ControlInput, &'static str> {
        if !self.can_send_input() {
            return Err("제어권을 먼저 넘겨받아 주세요.");
        }
        if !self.actions.unicode_text {
            return Err("이 실행 화면은 텍스트 입력을 지원하지 않아요.");
        }
        if is_composing {
            return Err("한글 조합 중에는 입력을 보낼 수 없어요.");
        }
        if text.is_empty() {
            return Err("보낼 글자를 입력해 주세요.");
        }
        if text.len() > LIVE_SURFACE_MAX_TEXT_BYTES {
            return Err("한 번에 최대 4096바이트까지만 보낼 수 있어요.");
        }
        let input = ControlInput {
            input_id,
            control_epoch: Some(self.control_epoch),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Text {
                text: text.to_owned(),
                composing: Some(false),
            },
        };
        input.validate().map_err(|_| "입력 값이 올바르지 않아요.")?;
        Ok(input)
    }

    pub fn build_key_input(&self, key: LiveSurfaceKey, input_id: String) -> Option<ControlInput> {
        if !self.can_send_input() {
            return None;
        }
        let allowed = match key {
            LiveSurfaceKey::Home => self.actions.home,
            LiveSurfaceKey::Back => self.supports_back_button(),
            LiveSurfaceKey::Enter => self.actions.enter,
        };
        if !allowed {
            return None;
        }
        let input = ControlInput {
            input_id,
            control_epoch: Some(self.control_epoch),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Key { key },
        };
        input.validate().ok().map(|()| input)
    }

    pub fn placeholder_text_ko(&self) -> &'static str {
        if self.is_blocked_display() {
            return blocked_reason_message_ko(self.reason_code.as_deref());
        }
        match self.state {
            LiveSurfaceState::Starting => "실행 화면을 여는 중이에요...",
            LiveSurfaceState::Live => "첫 프레임을 기다리는 중이에요...",
            LiveSurfaceState::Paused => "일시정지된 상태예요.",
            LiveSurfaceState::Reconnecting => "다시 연결하는 중이에요...",
            LiveSurfaceState::Ended => "실행 화면이 종료되었어요.",
            LiveSurfaceState::Error => "실행 화면 연결에 문제가 있어요.",
            LiveSurfaceState::Unknown => "지원하지 않는 실행 화면 상태예요.",
        }
    }
}

pub fn clamp_normalized_point(x: f64, y: f64) -> Option<LiveSurfaceNormalizedPoint> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(LiveSurfaceNormalizedPoint {
        x: x.clamp(0.0, 1.0),
        y: y.clamp(0.0, 1.0),
    })
}

pub fn is_blocked_reason_code(reason: Option<&str>) -> bool {
    matches!(
        reason,
        Some(
            "sensitive_screen"
                | LIVE_SURFACE_ERROR_SENSITIVE_SCREEN
                | LIVE_SURFACE_ERROR_DEVICE_LOCKED
                | "sensitivescreen"
                | "devicelocked"
        )
    )
}

pub fn blocked_reason_message_ko(reason: Option<&str>) -> &'static str {
    match reason {
        Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED | "devicelocked") => {
            "기기가 잠겨 있어 화면을 가렸어요."
        }
        _ => "민감한 화면이 감지되어 미러링을 잠시 멈췄어요.",
    }
}

pub fn surface_kind_label_ko(kind: LiveSurfaceKind) -> &'static str {
    match kind {
        LiveSurfaceKind::Android => "Android",
        LiveSurfaceKind::Ios => "iOS",
        LiveSurfaceKind::Chrome => "Chrome",
        LiveSurfaceKind::Unknown => "실행 화면",
    }
}

pub fn surface_state_label_ko(state: LiveSurfaceState) -> &'static str {
    match state {
        LiveSurfaceState::Starting => "연결 중",
        LiveSurfaceState::Live => "실시간",
        LiveSurfaceState::Paused => "일시정지",
        LiveSurfaceState::Reconnecting => "재연결",
        LiveSurfaceState::Ended => "종료",
        LiveSurfaceState::Error => "오류",
        LiveSurfaceState::Unknown => "알 수 없음",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::live_surface::{
        ControlEpochEvent, LiveSurfaceEndedEvent, LiveSurfaceReadyEvent,
    };

    fn sample_summary(id: &str, session_id: &str, kind: LiveSurfaceKind) -> LiveSurfaceSummary {
        LiveSurfaceSummary {
            surface_id: id.to_owned(),
            session_id: session_id.to_owned(),
            kind,
            state: LiveSurfaceState::Live,
            display_name: format!("Device {id}"),
            subtitle: Some("target-1".to_owned()),
            actions: LiveSurfaceActionCapabilities {
                tap: true,
                swipe: true,
                unicode_text: true,
                home: true,
                back: true,
                enter: true,
            },
            control_epoch: 1,
            control_owner: LiveSurfaceControlOwnerKind::None,
            control_owner_label: None,
            can_control: true,
            geometry: Some(LiveSurfaceGeometry {
                width: 400,
                height: 800,
                rotation_deg: 0,
            }),
            last_frame_at: None,
            active_viewers: 1,
            generation: 1,
            reason_code: None,
            message: None,
        }
    }

    #[test]
    fn session_switch_resets_state_and_rejects_stale_surface_list() {
        let mut st = LiveSurfaceViewState::default();
        st.reset_for_session(Some("sess-a".to_owned()));
        assert!(st.apply_surface_list(
            "sess-a",
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary("s1", "sess-a", LiveSurfaceKind::Android)],
                mobile_single_surface_enforced: true,
            }
        ));
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);
        assert_eq!(st.active_surface_id.as_deref(), Some("s1"));
        st.holds_local_control_lease = true;
        st.in_flight_frame = Some((1, 42));

        st.reset_for_session(Some("sess-b".to_owned()));
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        assert!(st.surfaces.is_empty());
        assert!(st.active_surface_id.is_none());
        assert!(!st.holds_local_control_lease);
        assert!(st.in_flight_frame.is_none());

        assert!(!st.apply_surface_list(
            "sess-a",
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary("s1", "sess-a", LiveSurfaceKind::Android)],
                mobile_single_surface_enforced: true,
            }
        ));
        assert!(st.surfaces.is_empty());
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
    }

    #[test]
    fn pip_and_right_panel_mode_transitions_and_dismiss_stickiness() {
        let mut st = LiveSurfaceViewState::default();
        st.reset_for_session(Some("sess-1".to_owned()));
        st.apply_surface_list(
            "sess-1",
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary("s1", "sess-1", LiveSurfaceKind::Chrome)],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);

        st.expand_to_right_panel();
        assert_eq!(st.mode, LiveSurfacePanelMode::RightPanel);

        st.collapse_to_pip();
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);

        st.dismiss();
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        st.apply_surface_list(
            "sess-1",
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary("s1", "sess-1", LiveSurfaceKind::Chrome)],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        st.open_pip();
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);
    }

    #[test]
    fn conflict_in_use_and_archived_errors_format_plain_korean() {
        let mut st = LiveSurfaceViewState::default();
        for (code, expected) in [
            ("in_use", "사용 중"),
            ("session_archived", "보관된 대화"),
            ("project_archived", "보관된 프로젝트"),
        ] {
            let err = DeskError::HttpStatus {
                status: 409,
                message: serde_json::json!({
                    "error": { "code": code, "message": "raw internal text" }
                })
                .to_string(),
            };
            st.apply_api_error(&err);
            let msg = st.error_message.as_deref().unwrap();
            assert!(msg.contains(expected), "expected {expected} in {msg}");
            assert!(!msg.contains("raw internal text"));
        }
    }

    #[test]
    fn input_forwarding_clamps_coordinates_blocks_ime_and_hides_ios_back() {
        let mut st = LiveSurfaceViewState::default();
        st.reset_for_session(Some("sess-1".to_owned()));
        st.apply_server_event(LiveSurfaceServerMessage::Ready(LiveSurfaceReadyEvent {
            surface_id: "surf-ios-1".to_owned(),
            kind: LiveSurfaceKind::Ios,
            state: LiveSurfaceState::Live,
            generation: 1,
            control_epoch: 5,
            control_owner: LiveSurfaceControlOwnerKind::None,
            can_control: true,
            actions: LiveSurfaceActionCapabilities {
                tap: true,
                swipe: true,
                unicode_text: true,
                home: true,
                back: true,
                enter: true,
            },
            max_in_flight_frames: 1,
            geometry: None,
        }));
        assert!(
            st.build_tap_input(
                LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                "in-1".to_owned()
            )
            .is_none()
        );

        st.pending_claim_request = true;
        st.apply_server_event(LiveSurfaceServerMessage::ControlChanged(
            ControlEpochEvent {
                surface_id: "surf-ios-1".to_owned(),
                control_epoch: 6,
                control_owner: LiveSurfaceControlOwnerKind::User,
                control_owner_label: Some("Mac".to_owned()),
                can_control: true,
                previous_epoch: Some(5),
                reason_code: None,
            },
        ));
        assert!(st.can_send_input());
        assert!(!st.supports_back_button());
        assert!(
            st.build_key_input(LiveSurfaceKey::Back, "k-back".to_owned())
                .is_none()
        );
        assert!(
            st.build_key_input(LiveSurfaceKey::Home, "k-home".to_owned())
                .is_some()
        );

        let tap = st
            .build_tap_input(
                LiveSurfaceNormalizedPoint { x: 1.5, y: -0.2 },
                "t-1".to_owned(),
            )
            .unwrap();
        assert_eq!(tap.control_epoch, Some(6));
        match tap.action {
            LiveSurfaceInputAction::Tap { point } => {
                assert_eq!(point.x, 1.0);
                assert_eq!(point.y, 0.0);
            }
            other => panic!("expected tap, got {other:?}"),
        }

        assert!(
            st.build_text_input("안녕", true, "txt-1".to_owned())
                .is_err()
        );
        assert!(
            st.build_text_input(&"a".repeat(5000), false, "txt-2".to_owned())
                .is_err()
        );
        assert!(
            st.build_text_input("안녕", false, "txt-3".to_owned())
                .is_ok()
        );

        let effect =
            st.apply_server_event(LiveSurfaceServerMessage::Ended(LiveSurfaceEndedEvent {
                surface_id: "surf-ios-1".to_owned(),
                generation: 1,
                reason_code: Some("session_archived".to_owned()),
                message: None,
            }));
        assert!(effect.discard_frame);
        assert!(effect.disconnect);
        assert!(!st.can_send_input());
    }
}
