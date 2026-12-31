use crate::ui_components::nara::NaraDisplayLang;
use desk_protocol::live_surface::{
    CAP_LIVE_REMOTE_CONTROL, CAP_LIVE_SURFACE, ControlInput, LIVE_SURFACE_ERROR_CONTROL_NOT_HELD,
    LIVE_SURFACE_ERROR_DEVICE_LOCKED, LIVE_SURFACE_ERROR_FORBIDDEN,
    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN, LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH,
    LIVE_SURFACE_MAX_TEXT_BYTES, LiveSurfaceActionCapabilities, LiveSurfaceControlOwnerKind,
    LiveSurfaceInputAction, LiveSurfaceKey, LiveSurfaceKind, LiveSurfaceListResponse,
    LiveSurfaceNormalizedPoint, LiveSurfaceServerMessage, LiveSurfaceState, LiveSurfaceSummary,
    live_surface_error_message_en, live_surface_error_message_ko,
};
use desk_protocol::{CAPABILITIES_SCHEMA, Capabilities, CapabilityState, DeskError};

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
    pub display_lang: NaraDisplayLang,
    pub session_id: Option<String>,
    pub connection_generation: u64,
    pub capabilities: Option<Capabilities>,
    pub surfaces: Vec<LiveSurfaceSummary>,
    pub active_surface_id: Option<String>,
    pub mode: LiveSurfacePanelMode,
    pub dismissed: bool,
    pub connected: bool,
    pub stream_reconnecting: bool,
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
    pub reason_code: Option<String>,
    pub error_message: Option<String>,
    pub text_notice: Option<String>,
    pub dropped_frames: u32,
    pub rotated_surface_ids: std::collections::HashSet<String>,
    pub confirm_delete_surface_id: Option<String>,
    pub previous_surface_id: Option<String>,
    pub expanded: bool,
}

impl Default for LiveSurfaceViewState {
    fn default() -> Self {
        Self {
            display_lang: NaraDisplayLang::Ko,
            session_id: None,
            connection_generation: 0,
            capabilities: None,
            surfaces: Vec::new(),
            active_surface_id: None,
            mode: LiveSurfacePanelMode::Hidden,
            dismissed: false,
            connected: false,
            stream_reconnecting: false,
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
            reason_code: None,
            error_message: None,
            text_notice: None,
            dropped_frames: 0,
            rotated_surface_ids: std::collections::HashSet::new(),
            confirm_delete_surface_id: None,
            previous_surface_id: None,
            expanded: false,
        }
    }
}

pub fn is_live_surface_capability_available(caps: Option<&Capabilities>, key: &str) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    if caps.schema != CAPABILITIES_SCHEMA {
        return false;
    }
    matches!(caps.items.get(key), Some(CapabilityState::Available))
}

pub fn is_surface_supported_by_capabilities(
    caps: Option<&Capabilities>,
    kind: LiveSurfaceKind,
) -> bool {
    if !is_live_surface_capability_available(caps, CAP_LIVE_SURFACE) {
        return false;
    }
    match kind.capability_key() {
        Some(key) => is_live_surface_capability_available(caps, key),
        None => false,
    }
}

pub fn is_supported_kind(kind: LiveSurfaceKind) -> bool {
    matches!(
        kind,
        LiveSurfaceKind::Android | LiveSurfaceKind::Ios | LiveSurfaceKind::Chrome
    )
}

impl LiveSurfaceViewState {
    pub fn reset_for_session(&mut self, next_session_id: Option<String>, conn_gen: u64) {
        let capabilities = self.capabilities.clone();
        let display_lang = self.display_lang;
        *self = Self {
            display_lang,
            session_id: next_session_id,
            connection_generation: conn_gen,
            capabilities,
            ..Self::default()
        };
    }

    pub fn has_live_surface_capability(&self) -> bool {
        is_live_surface_capability_available(self.capabilities.as_ref(), CAP_LIVE_SURFACE)
    }

    pub fn has_remote_control_capability(&self) -> bool {
        self.has_live_surface_capability()
            && is_live_surface_capability_available(
                self.capabilities.as_ref(),
                CAP_LIVE_REMOTE_CONTROL,
            )
    }

    pub fn active_surface(&self) -> Option<&LiveSurfaceSummary> {
        let id = self.active_surface_id.as_deref()?;
        self.surfaces.iter().find(|s| s.surface_id == id)
    }

    pub fn is_active_rotated(&self) -> bool {
        self.active_surface_id
            .as_deref()
            .is_some_and(|id| self.rotated_surface_ids.contains(id))
    }

    pub fn toggle_active_rotation(&mut self) -> bool {
        let Some(id) = self.active_surface_id.clone() else {
            return false;
        };
        if self.rotated_surface_ids.remove(&id) {
            false
        } else {
            self.rotated_surface_ids.insert(id);
            true
        }
    }

    pub fn can_render_frame(&self) -> bool {
        self.connected
            && is_surface_supported_by_capabilities(self.capabilities.as_ref(), self.kind)
            && is_supported_kind(self.kind)
            && !self.is_blocked_display()
            && !matches!(
                self.state,
                LiveSurfaceState::Ended | LiveSurfaceState::Error | LiveSurfaceState::Reconnecting
            )
    }

    pub fn can_capture_frame(&self, frame_generation: Option<u64>) -> bool {
        let Some(frame_gen) = frame_generation else {
            return false;
        };
        frame_gen == self.generation
            && self.active_surface_id.is_some()
            && self.can_control
            && self.has_remote_control_capability()
            && self.can_render_frame()
    }

    pub fn is_offline_or_disconnected(&self) -> bool {
        !self.connected
            || matches!(
                self.state,
                LiveSurfaceState::Reconnecting | LiveSurfaceState::Ended | LiveSurfaceState::Error
            )
    }

    pub fn can_power_off_active(&self) -> bool {
        self.active_surface_id.is_some()
            && self.has_live_surface_capability()
            && self.has_remote_control_capability()
            && self.can_control
    }

    pub fn request_delete_confirmation(&mut self) -> bool {
        if !self.can_power_off_active() {
            self.confirm_delete_surface_id = None;
            return false;
        }
        self.confirm_delete_surface_id = self.active_surface_id.clone();
        self.confirm_delete_surface_id.is_some()
    }

    pub fn cancel_delete_confirmation(&mut self) -> bool {
        self.confirm_delete_surface_id.take().is_some()
    }

    pub fn confirm_delete_matches_active(&self) -> bool {
        self.can_power_off_active()
            && self.confirm_delete_surface_id.is_some()
            && self.confirm_delete_surface_id == self.active_surface_id
    }

    pub fn apply_capabilities_filter(&mut self) -> bool {
        let caps = self.capabilities.as_ref();
        self.surfaces
            .retain(|s| is_surface_supported_by_capabilities(caps, s.kind));
        let active_missing = self
            .active_surface_id
            .as_deref()
            .is_some_and(|id| !self.surfaces.iter().any(|s| s.surface_id == id));
        if active_missing {
            self.confirm_delete_surface_id = None;
            self.active_surface_id = self.surfaces.first().map(|s| s.surface_id.clone());
            if self.active_surface_id.is_some() {
                self.seed_from_active_summary();
            } else {
                self.mode = LiveSurfacePanelMode::Hidden;
                self.reset_stream_fields();
            }
            return true;
        }
        if !self.can_power_off_active() {
            self.confirm_delete_surface_id = None;
        }
        false
    }

    #[cfg(test)]
    pub fn apply_surface_list(
        &mut self,
        session_id: &str,
        conn_gen: u64,
        list: LiveSurfaceListResponse,
    ) -> bool {
        self.apply_surface_list_preserving(session_id, conn_gen, list, None)
    }

    pub fn apply_surface_list_preserving(
        &mut self,
        session_id: &str,
        conn_gen: u64,
        list: LiveSurfaceListResponse,
        preserve_surface_id: Option<&str>,
    ) -> bool {
        if self.session_id.as_deref() != Some(session_id) || self.connection_generation != conn_gen
        {
            return false;
        }
        let caps = self.capabilities.as_ref();
        let raw_contains_preserve_id =
            preserve_surface_id.is_some_and(|id| list.surfaces.iter().any(|s| s.surface_id == id));
        let mut filtered: Vec<LiveSurfaceSummary> = list
            .surfaces
            .into_iter()
            .filter(|s| is_surface_supported_by_capabilities(caps, s.kind))
            .collect();
        let mut preserved_active = false;
        if let Some(preserve_id) = preserve_surface_id
            && self.active_surface_id.as_deref() == Some(preserve_id)
            && !raw_contains_preserve_id
            && let Some(pos) = self
                .surfaces
                .iter()
                .position(|s| s.surface_id == preserve_id)
        {
            let existing = self.surfaces[pos].clone();
            if is_surface_supported_by_capabilities(caps, existing.kind) {
                let insert_at = pos.min(filtered.len());
                filtered.insert(insert_at, existing);
                preserved_active = true;
            }
        }
        let prev_active = self.active_surface_id.clone();
        self.surfaces = filtered;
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
        } else if !preserved_active {
            self.merge_active_summary();
        }
        if self.mode == LiveSurfacePanelMode::Hidden && !self.dismissed {
            self.mode = LiveSurfacePanelMode::Pip;
        }
        prev_active != self.active_surface_id
    }

    fn merge_active_summary(&mut self) {
        let Some(summary) = self.active_surface().cloned() else {
            return;
        };
        if summary.generation < self.generation {
            return;
        }
        let is_stale_epoch = summary.control_epoch < self.control_epoch;
        self.kind = summary.kind;
        if !self.connected
            || (summary.state != LiveSurfaceState::Starting
                && !(self.stream_reconnecting && summary.state == LiveSurfaceState::Live))
        {
            self.state = summary.state;
        }
        self.generation = self.generation.max(summary.generation);
        self.actions = summary.actions;
        if !is_stale_epoch {
            let keep_lease = self.holds_local_control_lease
                && summary.can_control
                && self.has_remote_control_capability()
                && summary.control_owner == LiveSurfaceControlOwnerKind::User
                && summary.control_epoch == self.control_epoch;
            self.control_epoch = summary.control_epoch;
            self.control_owner = summary.control_owner;
            self.control_owner_label = summary.control_owner_label;
            self.can_control = summary.can_control;
            self.holds_local_control_lease = keep_lease;
            self.reason_code = summary.reason_code;
            if !self.can_power_off_active() {
                self.confirm_delete_surface_id = None;
            }
        }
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
            self.reason_code = summary.reason_code;
            if !self.can_power_off_active() {
                self.confirm_delete_surface_id = None;
            }
        }
    }

    pub fn reset_stream_fields(&mut self) {
        self.connected = false;
        self.stream_reconnecting = false;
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
        self.reason_code = None;
        self.text_notice = None;
        self.dropped_frames = 0;
        self.confirm_delete_surface_id = None;
    }

    pub fn select_surface(&mut self, surface_id: &str) -> bool {
        if self.active_surface_id.as_deref() == Some(surface_id) {
            return false;
        }
        if !self.surfaces.iter().any(|s| s.surface_id == surface_id) {
            return false;
        }
        self.previous_surface_id = self.active_surface_id.clone();
        self.active_surface_id = Some(surface_id.to_owned());
        self.error_message = None;
        self.seed_from_active_summary();
        true
    }

    pub fn open_pip(&mut self) {
        if self.active_surface_id.is_some() && self.has_live_surface_capability() {
            self.dismissed = false;
            self.mode = LiveSurfacePanelMode::Pip;
        }
    }

    pub fn expand_to_right_panel(&mut self) {
        if self.active_surface_id.is_some() && self.has_live_surface_capability() {
            self.dismissed = false;
            self.mode = LiveSurfacePanelMode::RightPanel;
        }
    }

    pub fn collapse_to_pip(&mut self) {
        self.confirm_delete_surface_id = None;
        self.expanded = false;
        if self.active_surface_id.is_some() && self.has_live_surface_capability() {
            self.mode = LiveSurfacePanelMode::Pip;
        } else {
            self.mode = LiveSurfacePanelMode::Hidden;
        }
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
        self.expanded = false;
        self.mode = LiveSurfacePanelMode::Hidden;
        self.holds_local_control_lease = false;
        self.pending_claim_request = false;
        self.text_notice = None;
        self.confirm_delete_surface_id = None;
        self.dropped_frames = 0;
    }

    pub fn remove_surface(&mut self, surface_id: &str) -> bool {
        let was_active = self.active_surface_id.as_deref() == Some(surface_id);
        if self.confirm_delete_surface_id.as_deref() == Some(surface_id) {
            self.confirm_delete_surface_id = None;
        }
        self.surfaces.retain(|s| s.surface_id != surface_id);
        if was_active {
            self.active_surface_id = self.surfaces.first().map(|s| s.surface_id.clone());
            if self.active_surface_id.is_some() {
                self.seed_from_active_summary();
                return true;
            }
            self.mode = LiveSurfacePanelMode::Hidden;
            self.reset_stream_fields();
        }
        false
    }

    pub fn promote_live_on_frame(&mut self) {
        if self.connected
            && !self.is_blocked_display()
            && !self.stream_reconnecting
            && matches!(
                self.state,
                LiveSurfaceState::Starting | LiveSurfaceState::Reconnecting
            )
        {
            self.state = LiveSurfaceState::Live;
        }
    }

    pub fn apply_api_error(&mut self, err: &DeskError) {
        self.error_message = Some(match self.display_lang {
            NaraDisplayLang::Ko => live_surface_error_message_ko(err),
            NaraDisplayLang::En => live_surface_error_message_en(err),
        });
    }

    pub fn apply_server_event(&mut self, event: LiveSurfaceServerMessage) -> ServerEventEffect {
        let lang = self.display_lang;
        let mut effect = ServerEventEffect::default();
        match event {
            LiveSurfaceServerMessage::Ready(ev) => {
                self.connected = true;
                self.stream_reconnecting = ev.state == LiveSurfaceState::Reconnecting;
                self.pending_claim_request = false;
                self.holds_local_control_lease = false;
                self.kind = ev.kind;
                self.state = ev.state;
                self.generation = ev.generation;
                self.control_epoch = ev.control_epoch;
                self.control_owner = ev.control_owner;
                self.can_control = ev.can_control;
                self.actions = ev.actions;
                self.reason_code = None;
                self.error_message = None;
            }
            LiveSurfaceServerMessage::State(ev) => {
                self.state = ev.state;
                self.stream_reconnecting = ev.state == LiveSurfaceState::Reconnecting;
                self.generation = ev.generation;
                let next_reason = ev.reason_code.or_else(|| {
                    ev.pause_reason
                        .map(|r| format!("{r:?}").to_ascii_lowercase())
                });
                self.reason_code = next_reason;
                if self.is_blocked_display()
                    || matches!(
                        ev.state,
                        LiveSurfaceState::Reconnecting | LiveSurfaceState::Ended
                    )
                {
                    self.dropped_frames = 0;
                    self.text_notice = None;
                    effect.discard_frame = true;
                }
                if matches!(
                    ev.state,
                    LiveSurfaceState::Paused | LiveSurfaceState::Reconnecting
                ) {
                    self.pending_claim_request = false;
                }
                if ev.state == LiveSurfaceState::Ended {
                    self.connected = false;
                    self.holds_local_control_lease = false;
                    self.pending_claim_request = false;
                    self.confirm_delete_surface_id = None;
                    effect.disconnect = true;
                    effect.surface_ended = true;
                }
            }
            LiveSurfaceServerMessage::ControlChanged(ev) => {
                let keep_lease = ev.can_control
                    && self.has_remote_control_capability()
                    && ev.control_owner == LiveSurfaceControlOwnerKind::User
                    && ev.control_epoch == self.control_epoch
                    && self.holds_local_control_lease;
                let granted = ev.can_control
                    && self.has_remote_control_capability()
                    && ev.control_owner == LiveSurfaceControlOwnerKind::User
                    && (self.pending_claim_request || keep_lease);
                self.pending_claim_request = false;
                self.control_epoch = ev.control_epoch;
                self.control_owner = ev.control_owner;
                self.control_owner_label = ev.control_owner_label;
                self.can_control = ev.can_control;
                self.holds_local_control_lease = granted;
                if !self.can_power_off_active() {
                    self.confirm_delete_surface_id = None;
                }
            }
            LiveSurfaceServerMessage::Geometry(ev) => {
                self.generation = ev.generation;
            }
            LiveSurfaceServerMessage::InputAck(ev) => {
                self.control_epoch = ev.control_epoch;
                if ev.accepted {
                    self.text_notice = None;
                } else {
                    self.text_notice = Some(
                        lang.text("입력이 적용되지 않았어요.", "The input was not applied.")
                            .to_owned(),
                    );
                }
            }
            LiveSurfaceServerMessage::Error(ev) => {
                self.pending_claim_request = false;
                if let Some(epoch) = ev.control_epoch {
                    self.control_epoch = epoch;
                }
                if matches!(
                    ev.code.as_str(),
                    LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH | LIVE_SURFACE_ERROR_CONTROL_NOT_HELD
                ) {
                    self.holds_local_control_lease = false;
                    self.error_message = Some(
                        lang.text(
                            "제어권이 변경되었어요. 다시 넘겨받은 뒤 조작해 주세요.",
                            "Control changed hands. Take control again to continue.",
                        )
                        .to_owned(),
                    );
                } else if ev.code == LIVE_SURFACE_ERROR_FORBIDDEN
                    || ev.code == "unauthorized"
                    || ev.code == "session_revoked"
                {
                    self.connected = false;
                    self.stream_reconnecting = false;
                    self.can_control = false;
                    self.holds_local_control_lease = false;
                    self.confirm_delete_surface_id = None;
                    self.text_notice = None;
                    self.state = LiveSurfaceState::Ended;
                    self.error_message = Some(
                        lang.text(
                            "이 세션에서는 실시간 실행 화면을 조작할 권한이 없어요.",
                            "This session isn't allowed to control the live screen.",
                        )
                        .to_owned(),
                    );
                    effect.discard_frame = true;
                    effect.disconnect = true;
                } else if is_blocked_reason_code(Some(&ev.code)) {
                    self.reason_code = Some(ev.code);
                    self.holds_local_control_lease = false;
                    self.text_notice = None;
                    self.error_message =
                        Some(blocked_reason_message(self.reason_code.as_deref(), lang).to_owned());
                    effect.discard_frame = true;
                } else {
                    self.holds_local_control_lease = false;
                    self.text_notice = None;
                    self.error_message = Some(
                        lang.text(
                            "실행 화면 오류가 발생했어요. 다시 연결해 주세요.",
                            "The live screen had an error. Reconnect.",
                        )
                        .to_owned(),
                    );
                    effect.discard_frame = true;
                }
            }
            LiveSurfaceServerMessage::Ended(ev) => {
                self.connected = false;
                self.stream_reconnecting = false;
                self.state = LiveSurfaceState::Ended;
                self.generation = ev.generation;
                self.holds_local_control_lease = false;
                self.pending_claim_request = false;
                self.confirm_delete_surface_id = None;
                self.text_notice = None;
                self.reason_code = ev.reason_code;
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
            && self.has_remote_control_capability()
            && is_surface_supported_by_capabilities(self.capabilities.as_ref(), self.kind)
            && is_supported_kind(self.kind)
            && self.can_control
            && !self.is_blocked_display()
            && matches!(
                self.state,
                LiveSurfaceState::Live | LiveSurfaceState::Paused
            )
    }

    pub fn can_send_input(&self) -> bool {
        self.connected
            && self.has_remote_control_capability()
            && is_surface_supported_by_capabilities(self.capabilities.as_ref(), self.kind)
            && is_supported_kind(self.kind)
            && self.can_control
            && self.control_owner == LiveSurfaceControlOwnerKind::User
            && self.holds_local_control_lease
            && self.state == LiveSurfaceState::Live
            && !self.is_blocked_display()
    }

    pub fn supports_back_button(&self) -> bool {
        self.actions.back
            && self.kind == LiveSurfaceKind::Android
            && self.kind.supports_back_button()
    }

    pub fn supports_home_button(&self) -> bool {
        self.actions.home && self.kind != LiveSurfaceKind::Chrome
    }

    pub fn supports_rotate(&self) -> bool {
        matches!(self.kind, LiveSurfaceKind::Android | LiveSurfaceKind::Ios)
    }

    pub fn supports_recents(&self) -> bool {
        self.actions.swipe && matches!(self.kind, LiveSurfaceKind::Android | LiveSurfaceKind::Ios)
    }

    pub fn toggle_expanded(&mut self) -> bool {
        self.expanded = !self.expanded;
        self.expanded
    }

    pub fn previous_surface(&self) -> Option<&LiveSurfaceSummary> {
        let prev_id = self.previous_surface_id.as_deref()?;
        if Some(prev_id) == self.active_surface_id.as_deref() {
            return None;
        }
        self.surfaces.iter().find(|s| s.surface_id == prev_id)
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

    pub fn build_swipe_input(
        &self,
        start: LiveSurfaceNormalizedPoint,
        end: LiveSurfaceNormalizedPoint,
        duration_ms: u32,
        input_id: String,
    ) -> Option<ControlInput> {
        if !self.can_send_input() || !self.actions.swipe || duration_ms == 0 {
            return None;
        }
        let start = clamp_normalized_point(start.x, start.y)?;
        let end = clamp_normalized_point(end.x, end.y)?;
        let input = ControlInput {
            input_id,
            control_epoch: Some(self.control_epoch),
            is_composing: Some(false),
            action: LiveSurfaceInputAction::Swipe {
                start,
                end,
                duration_ms,
            },
        };
        input.validate().ok().map(|()| input)
    }

    pub fn build_pointer_release_input(
        &self,
        start: LiveSurfaceNormalizedPoint,
        end: LiveSurfaceNormalizedPoint,
        min_distance: f64,
        duration_ms: u32,
        swipe_id: String,
        tap_id: String,
    ) -> Option<ControlInput> {
        if !self.can_send_input() {
            return None;
        }
        let dist = (end.x - start.x).hypot(end.y - start.y);
        if dist > min_distance {
            if self.actions.swipe {
                return self.build_swipe_input(start, end, duration_ms, swipe_id);
            }
            return None;
        }
        self.build_tap_input(end, tap_id)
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
        let lang = self.display_lang;
        if !self.can_send_input() {
            return Err(lang.text("제어권을 먼저 넘겨받아 주세요.", "Take control first."));
        }
        if !self.actions.unicode_text {
            return Err(lang.text(
                "이 실행 화면은 텍스트 입력을 지원하지 않아요.",
                "This live screen doesn't support text input.",
            ));
        }
        if is_composing {
            return Err(lang.text(
                "한글 조합 중에는 입력을 보낼 수 없어요.",
                "Input can't be sent while a character is still being composed.",
            ));
        }
        if text.is_empty() {
            return Err(lang.text("보낼 글자를 입력해 주세요.", "Enter text to send."));
        }
        if text.len() > LIVE_SURFACE_MAX_TEXT_BYTES {
            return Err(lang.text(
                "한 번에 최대 4096바이트까지만 보낼 수 있어요.",
                "Up to 4,096 bytes can be sent at a time.",
            ));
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
        input
            .validate()
            .map_err(|_| lang.text("입력 값이 올바르지 않아요.", "The input is not valid."))?;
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

    pub fn placeholder_text(&self) -> &'static str {
        let lang = self.display_lang;
        if self.is_blocked_display() {
            return blocked_reason_message(self.reason_code.as_deref(), lang);
        }
        match self.state {
            LiveSurfaceState::Starting => {
                lang.text("실행 화면을 여는 중이에요...", "Opening the live screen…")
            }
            LiveSurfaceState::Live => lang.text(
                "첫 프레임을 기다리는 중이에요...",
                "Waiting for the first frame…",
            ),
            LiveSurfaceState::Paused => lang.text("일시정지된 상태예요.", "Paused."),
            LiveSurfaceState::Reconnecting => {
                lang.text("다시 연결하는 중이에요...", "Reconnecting…")
            }
            LiveSurfaceState::Ended => {
                lang.text("실행 화면이 종료되었어요.", "The live screen ended.")
            }
            LiveSurfaceState::Error => lang.text(
                "실행 화면 연결에 문제가 있어요.",
                "The live screen connection has a problem.",
            ),
            LiveSurfaceState::Unknown => lang.text(
                "지원하지 않는 실행 화면 상태예요.",
                "This live screen state is not supported.",
            ),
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

pub fn blocked_reason_message(reason: Option<&str>, lang: NaraDisplayLang) -> &'static str {
    match reason {
        Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED | "devicelocked") => lang.text(
            "기기가 잠겨 있어 화면을 가렸어요.",
            "The device is locked, so the screen is hidden.",
        ),
        _ => lang.text(
            "민감한 화면이 감지되어 미러링을 잠시 멈췄어요.",
            "A sensitive screen was detected, so mirroring is paused.",
        ),
    }
}

pub fn surface_kind_label(kind: LiveSurfaceKind, lang: NaraDisplayLang) -> &'static str {
    match kind {
        LiveSurfaceKind::Android => "Android",
        LiveSurfaceKind::Ios => "iOS",
        LiveSurfaceKind::Chrome => "Chrome",
        LiveSurfaceKind::Unknown => lang.text("실행 화면", "Live screen"),
    }
}

pub fn surface_state_label(state: LiveSurfaceState, lang: NaraDisplayLang) -> &'static str {
    match state {
        LiveSurfaceState::Starting => lang.text("연결 중", "Connecting"),
        LiveSurfaceState::Live => lang.text("실시간", "Live"),
        LiveSurfaceState::Paused => lang.text("일시정지", "Paused"),
        LiveSurfaceState::Reconnecting => lang.text("재연결", "Reconnecting"),
        LiveSurfaceState::Ended => lang.text("종료", "Ended"),
        LiveSurfaceState::Error => lang.text("오류", "Error"),
        LiveSurfaceState::Unknown => lang.text("알 수 없음", "Unknown"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::live_surface::{
        CAP_LIVE_ANDROID, CAP_LIVE_CHROME, CAP_LIVE_IOS, ControlEpochEvent, ErrorEvent,
        LiveSurfaceEndedEvent, LiveSurfaceGeometry, LiveSurfaceReadyEvent,
    };
    use std::collections::BTreeMap;

    fn caps_with(keys: &[&str]) -> Capabilities {
        let mut items = BTreeMap::new();
        for key in keys {
            items.insert((*key).to_owned(), CapabilityState::Available);
        }
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        }
    }

    fn all_live_caps() -> Capabilities {
        caps_with(&[
            CAP_LIVE_SURFACE,
            CAP_LIVE_ANDROID,
            CAP_LIVE_IOS,
            CAP_LIVE_CHROME,
            CAP_LIVE_REMOTE_CONTROL,
        ])
    }

    fn sample_summary(
        id: &str,
        session_id: &str,
        kind: LiveSurfaceKind,
        state: LiveSurfaceState,
    ) -> LiveSurfaceSummary {
        LiveSurfaceSummary {
            surface_id: id.to_owned(),
            session_id: session_id.to_owned(),
            kind,
            state,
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
    fn session_and_connection_generation_switch_reject_stale_surface_list() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-a".to_owned()), 1);
        assert!(st.apply_surface_list(
            "sess-a",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-a",
                    LiveSurfaceKind::Android,
                    LiveSurfaceState::Live,
                )],
                mobile_single_surface_enforced: true,
            }
        ));
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);
        assert_eq!(st.active_surface_id.as_deref(), Some("s1"));
        st.holds_local_control_lease = true;

        st.reset_for_session(Some("sess-a".to_owned()), 2);
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        assert!(st.surfaces.is_empty());
        assert!(st.active_surface_id.is_none());
        assert!(!st.holds_local_control_lease);

        assert!(!st.apply_surface_list(
            "sess-a",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-a",
                    LiveSurfaceKind::Android,
                    LiveSurfaceState::Live,
                )],
                mobile_single_surface_enforced: true,
            }
        ));
        assert!(st.surfaces.is_empty());
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
    }

    #[test]
    fn capabilities_gate_surface_visibility_and_remote_control_fail_closed() {
        let mut st = LiveSurfaceViewState::default();
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        assert!(!st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-1",
                    LiveSurfaceKind::Android,
                    LiveSurfaceState::Live,
                )],
                mobile_single_surface_enforced: true,
            }
        ));
        assert!(st.surfaces.is_empty());

        st.capabilities = Some(caps_with(&[CAP_LIVE_SURFACE, CAP_LIVE_ANDROID]));
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![
                    sample_summary(
                        "a1",
                        "sess-1",
                        LiveSurfaceKind::Android,
                        LiveSurfaceState::Live,
                    ),
                    sample_summary("i1", "sess-1", LiveSurfaceKind::Ios, LiveSurfaceState::Live),
                ],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.surfaces.len(), 1);
        assert_eq!(st.surfaces[0].surface_id, "a1");
        st.connected = true;
        assert!(!st.can_claim_control());
        assert!(!st.can_send_input());
    }

    #[test]
    fn pip_and_right_panel_mode_transitions_and_dismiss_stickiness() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-1",
                    LiveSurfaceKind::Chrome,
                    LiveSurfaceState::Live,
                )],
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
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-1",
                    LiveSurfaceKind::Chrome,
                    LiveSurfaceState::Live,
                )],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        st.open_pip();
        assert_eq!(st.mode, LiveSurfacePanelMode::Pip);
    }

    #[test]
    fn ready_clears_reason_code_ws_error_uses_fixed_korean_and_frame_promotes_live() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.reason_code = Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED.to_owned());

        st.apply_server_event(LiveSurfaceServerMessage::Ready(LiveSurfaceReadyEvent {
            surface_id: "s1".to_owned(),
            kind: LiveSurfaceKind::Android,
            state: LiveSurfaceState::Starting,
            generation: 1,
            control_epoch: 1,
            control_owner: LiveSurfaceControlOwnerKind::None,
            can_control: true,
            actions: LiveSurfaceActionCapabilities::default(),
            max_in_flight_frames: 1,
            geometry: None,
        }));
        assert!(st.reason_code.is_none());
        assert!(!st.can_render_frame() || st.state == LiveSurfaceState::Starting);

        st.promote_live_on_frame();
        assert_eq!(st.state, LiveSurfaceState::Live);

        let effect = st.apply_server_event(LiveSurfaceServerMessage::Error(ErrorEvent {
            code: "weird_internal_code".to_owned(),
            message: "SECRET_TOKEN_RAW".to_owned(),
            retryable: Some(false),
            control_epoch: None,
            input_id: None,
        }));
        assert!(effect.discard_frame);
        let msg = st.error_message.as_deref().unwrap();
        assert!(!msg.contains("SECRET_TOKEN_RAW"));
        assert!(msg.contains("실행 화면 오류"));
    }

    #[test]
    fn input_forwarding_blocks_unknown_kind_state_ime_and_hides_ios_back() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_server_event(LiveSurfaceServerMessage::Ready(LiveSurfaceReadyEvent {
            surface_id: "surf-ios-1".to_owned(),
            kind: LiveSurfaceKind::Unknown,
            state: LiveSurfaceState::Unknown,
            generation: 1,
            control_epoch: 5,
            control_owner: LiveSurfaceControlOwnerKind::User,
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
        assert!(!st.can_claim_control());
        assert!(!st.can_send_input());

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

    #[test]
    fn list_merge_updates_existing_surface_state_without_dropping_valid_lease() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![sample_summary(
                    "s1",
                    "sess-1",
                    LiveSurfaceKind::Android,
                    LiveSurfaceState::Starting,
                )],
                mobile_single_surface_enforced: true,
            },
        );
        st.connected = true;
        st.holds_local_control_lease = true;
        st.control_epoch = 3;
        let mut updated = sample_summary(
            "s1",
            "sess-1",
            LiveSurfaceKind::Android,
            LiveSurfaceState::Live,
        );
        updated.control_owner = LiveSurfaceControlOwnerKind::User;
        updated.control_epoch = 3;
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![updated],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.state, LiveSurfaceState::Live);
        assert!(st.holds_local_control_lease);

        let mut stale = sample_summary(
            "s1",
            "sess-1",
            LiveSurfaceKind::Android,
            LiveSurfaceState::Live,
        );
        stale.control_epoch = 2;
        stale.control_owner = LiveSurfaceControlOwnerKind::None;
        stale.reason_code = Some("stale_reason".to_owned());
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![stale],
                mobile_single_surface_enforced: true,
            },
        );
        assert_eq!(st.control_epoch, 3);
        assert_eq!(st.control_owner, LiveSurfaceControlOwnerKind::User);
        assert!(st.holds_local_control_lease);
        assert!(st.reason_code.is_none());
    }

    #[test]
    fn revoking_platform_capability_blocks_render_and_filters_active_surface() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(caps_with(&[
                CAP_LIVE_SURFACE,
                CAP_LIVE_ANDROID,
                CAP_LIVE_CHROME,
            ])),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![
                    sample_summary(
                        "a1",
                        "sess-1",
                        LiveSurfaceKind::Android,
                        LiveSurfaceState::Live,
                    ),
                    sample_summary(
                        "c1",
                        "sess-1",
                        LiveSurfaceKind::Chrome,
                        LiveSurfaceState::Live,
                    ),
                ],
                mobile_single_surface_enforced: true,
            },
        );
        st.connected = true;
        assert!(st.can_render_frame());

        st.capabilities = Some(caps_with(&[CAP_LIVE_SURFACE, CAP_LIVE_CHROME]));
        assert!(!st.can_render_frame());
        assert!(st.apply_capabilities_filter());
        assert_eq!(st.active_surface_id.as_deref(), Some("c1"));
        assert_eq!(st.surfaces.len(), 1);
    }

    #[test]
    fn power_off_confirmation_requires_permission_and_clears_on_switch_or_dismiss() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![
                    sample_summary(
                        "a1",
                        "sess-1",
                        LiveSurfaceKind::Android,
                        LiveSurfaceState::Live,
                    ),
                    sample_summary("i1", "sess-1", LiveSurfaceKind::Ios, LiveSurfaceState::Live),
                ],
                mobile_single_surface_enforced: true,
            },
        );
        st.connected = true;

        assert!(st.can_power_off_active());
        assert!(st.request_delete_confirmation());
        assert!(st.confirm_delete_matches_active());

        assert!(st.select_surface("i1"));
        assert!(!st.confirm_delete_matches_active());
        assert!(st.confirm_delete_surface_id.is_none());

        assert!(st.request_delete_confirmation());
        st.collapse_to_pip();
        assert!(st.confirm_delete_surface_id.is_none());
        assert!(!st.dismissed);

        st.expand_to_right_panel();
        assert!(st.request_delete_confirmation());
        st.dismiss();
        assert!(st.dismissed);
        assert!(st.confirm_delete_surface_id.is_none());
        assert_eq!(st.mode, LiveSurfacePanelMode::Hidden);
        assert_eq!(st.surfaces.len(), 2);

        st.can_control = false;
        assert!(!st.can_power_off_active());
        assert!(!st.request_delete_confirmation());
    }

    #[test]
    fn offline_state_and_remove_surface_preserve_other_devices() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![
                    sample_summary(
                        "a1",
                        "sess-1",
                        LiveSurfaceKind::Android,
                        LiveSurfaceState::Live,
                    ),
                    sample_summary(
                        "c1",
                        "sess-1",
                        LiveSurfaceKind::Chrome,
                        LiveSurfaceState::Live,
                    ),
                ],
                mobile_single_surface_enforced: true,
            },
        );
        assert!(st.is_offline_or_disconnected());
        st.connected = true;
        st.state = LiveSurfaceState::Live;
        assert!(!st.is_offline_or_disconnected());
        st.state = LiveSurfaceState::Reconnecting;
        assert!(st.is_offline_or_disconnected());

        assert!(st.remove_surface("a1"));
        assert_eq!(st.active_surface_id.as_deref(), Some("c1"));
        assert_eq!(st.surfaces.len(), 1);
    }

    #[test]
    fn swipe_input_respects_permission_action_flag_and_bounds() {
        let mut st = LiveSurfaceViewState {
            capabilities: Some(all_live_caps()),
            ..LiveSurfaceViewState::default()
        };
        st.reset_for_session(Some("sess-1".to_owned()), 1);
        let mut summary = sample_summary(
            "a1",
            "sess-1",
            LiveSurfaceKind::Android,
            LiveSurfaceState::Live,
        );
        summary.control_owner = LiveSurfaceControlOwnerKind::User;
        st.apply_surface_list(
            "sess-1",
            1,
            LiveSurfaceListResponse {
                surfaces: vec![summary],
                mobile_single_surface_enforced: true,
            },
        );
        st.connected = true;
        st.holds_local_control_lease = true;

        let swipe = st
            .build_swipe_input(
                LiveSurfaceNormalizedPoint { x: -0.1, y: 0.8 },
                LiveSurfaceNormalizedPoint { x: 1.2, y: 0.2 },
                250,
                "sw-1".to_owned(),
            )
            .expect("swipe allowed");
        match swipe.action {
            LiveSurfaceInputAction::Swipe {
                start,
                end,
                duration_ms,
            } => {
                assert_eq!(start.x, 0.0);
                assert_eq!(start.y, 0.8);
                assert_eq!(end.x, 1.0);
                assert_eq!(end.y, 0.2);
                assert_eq!(duration_ms, 250);
            }
            other => panic!("expected swipe, got {other:?}"),
        }

        assert!(
            st.build_swipe_input(
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.8 },
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.2 },
                0,
                "sw-0".to_owned(),
            )
            .is_none()
        );

        st.actions.swipe = false;
        assert!(
            st.build_swipe_input(
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.8 },
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.2 },
                250,
                "sw-off".to_owned(),
            )
            .is_none()
        );
        assert!(
            st.build_pointer_release_input(
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.8 },
                LiveSurfaceNormalizedPoint { x: 0.2, y: 0.2 },
                0.04,
                250,
                "sw-drag".to_owned(),
                "tap-drag".to_owned(),
            )
            .is_none()
        );
        let tap = st
            .build_pointer_release_input(
                LiveSurfaceNormalizedPoint { x: 0.5, y: 0.5 },
                LiveSurfaceNormalizedPoint { x: 0.51, y: 0.51 },
                0.04,
                250,
                "sw-short".to_owned(),
                "tap-short".to_owned(),
            )
            .expect("short press sends tap");
        assert!(matches!(tap.action, LiveSurfaceInputAction::Tap { .. }));
    }
}
