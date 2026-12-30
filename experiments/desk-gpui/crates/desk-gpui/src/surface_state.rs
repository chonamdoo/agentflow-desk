use std::collections::HashMap;

use desk_protocol::{AbortTarget, AfAbortOutcome, AfCard, AfState, HostMode};

/// Default request deadline before an unanswered abort request demotes to `Unknown` (Model 12 R4).
pub const DEFAULT_ABORT_REQUEST_DEADLINE_MS: u64 = 12_000;

/// Consecutive missed 5s heartbeats before showing the <=15s disconnect banner (§4.4).
pub const DISCONNECT_MISSED_HEARTBEATS_THRESHOLD: u32 = 2;

/// Five-state request banner defined by Model 12 (§6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestBanner {
    None,
    Requesting {
        target: AbortTarget,
        started_at_ms: u64,
        deadline_ms: u64,
    },
    Accepted {
        target: AbortTarget,
    },
    AbortingPendingDurability {
        target: AbortTarget,
    },
    Unknown {
        target: AbortTarget,
        board_shows_no_marker: bool,
    },
    Rejected {
        target: AbortTarget,
        exit_code: i32,
    },
}

impl RequestBanner {
    /// Returns the exact Korean headline for the banner; never emits `"미접수"`.
    pub fn headline(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Requesting { .. } => Some("요청 중".to_string()),
            Self::Accepted { .. } => Some("접수됨".to_string()),
            Self::AbortingPendingDurability { .. } => Some("취소 중 · 저장 확인 대기".to_string()),
            Self::Unknown { .. } => Some("접수 여부 미확인".to_string()),
            Self::Rejected { exit_code, .. } => Some(format!("이번 요청 거절됨({exit_code})")),
        }
    }

    /// Returns the secondary helper line for the banner.
    pub fn detail(&self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Requesting { .. } => Some("기한 안에 응답이 없으면 미확인으로 내려갑니다."),
            Self::Accepted { .. } => Some("전원이 나가도 남습니다. 표지가 디스크에 내려갔습니다."),
            Self::AbortingPendingDurability { .. } => {
                Some("지금 효력은 있습니다. 내구 접수는 아직 확정되지 않았습니다.")
            }
            Self::Unknown {
                board_shows_no_marker: true,
                ..
            } => Some("지금은 표지가 없어요 · 다시 누르기"),
            Self::Unknown {
                board_shows_no_marker: false,
                ..
            } => Some("보드를 다시 읽어 확인합니다. 같은 대상으로 다시 누를 수 있습니다."),
            Self::Rejected { .. } => {
                Some("이 호출만 접수되지 않았습니다. 다른 화면의 취소는 카드가 보여 줍니다.")
            }
        }
    }
}

/// Core-projected card state displayed directly from `af status --board`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardDisplayState {
    Live,
    Aborting,
    Cancelled,
    Done,
    Other(String),
}

impl CardDisplayState {
    pub fn from_card_state(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "ABORTING" => Self::Aborting,
            "CANCELLED" => Self::Cancelled,
            "DONE" | "COMPLETED" => Self::Done,
            "WORKING" | "RUNNING" | "QUEUED" | "IDLE" | "WAITING" | "NEEDS_YOU"
            | "READY_TO_MERGE" | "LIVE" => Self::Live,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Pinned abort request entry for a single card key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedAbortEntry {
    pub card_key: String,
    pub pinned_target: AbortTarget,
    pub banner: RequestBanner,
    pub want_cancel: bool,
}

/// Connection health state driven by 5s heartbeat pings and SSH tunnel lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionHealth {
    pub connected: bool,
    pub reconnecting: bool,
    pub consecutive_missed_heartbeats: u32,
    pub last_connected_at_hms: String,
    pub disconnect_reason: Option<String>,
}

impl Default for ConnectionHealth {
    fn default() -> Self {
        Self {
            connected: true,
            reconnecting: false,
            consecutive_missed_heartbeats: 0,
            last_connected_at_hms: "--:--:--".to_string(),
            disconnect_reason: None,
        }
    }
}

impl ConnectionHealth {
    pub fn disconnect_banner_text(&self) -> Option<String> {
        if self.connected {
            return None;
        }
        Some(
            if self.last_connected_at_hms.trim().is_empty()
                || self.last_connected_at_hms.trim() == "--:--:--"
            {
                "연결이 끊겼어요".to_string()
            } else {
                let raw = self.last_connected_at_hms.trim();
                let hhmm = if raw.len() >= 5 && raw.as_bytes().get(2) == Some(&b':') {
                    &raw[..5]
                } else {
                    raw
                };
                format!("연결이 끊겼어요 · {hhmm}까지 받음")
            },
        )
    }
}

/// Global host mode state for cloud VM (`normal | boot-hold | quarantine | adopting`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostModeState {
    pub mode: HostMode,
    pub headless_host: bool,
    pub can_resume: bool,
    pub resume_in_flight: bool,
    pub resume_error: Option<String>,
    pub reason: Option<String>,
    pub folded: bool,
    pub restarting: bool,
}

impl Default for HostModeState {
    fn default() -> Self {
        Self {
            mode: HostMode::Normal,
            headless_host: false,
            can_resume: false,
            resume_in_flight: false,
            resume_error: None,
            reason: None,
            folded: false,
            restarting: false,
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub struct Model12Mutants {
    pub optimistic: bool,
    pub eof_unknown: bool,
    pub code4_checks_pending: bool,
    pub board_aborting_effective_only: bool,
    pub code0_cancelled: bool,
    pub deadline: bool,
    pub status_reread: bool,
    pub offline_demotes: bool,
    pub pin_target: bool,
}

#[cfg(test)]
impl Default for Model12Mutants {
    fn default() -> Self {
        Self {
            optimistic: false,
            eof_unknown: true,
            code4_checks_pending: true,
            board_aborting_effective_only: true,
            code0_cancelled: false,
            deadline: true,
            status_reread: true,
            offline_demotes: true,
            pin_target: true,
        }
    }
}

use desk_ui_kit::nara::{
    HostAlertSnoozeStore, HostPressureKind, HostResourceNotice, HostResourcesSnapshot,
    RunningServerItem, ServerSourceKind, host_resource_notice_copy_for_device,
};

/// Pure Model 12 screen state machine and host-mode gatekeeper (zero GPUI dependencies).
#[derive(Debug, Clone)]
pub struct SurfaceState {
    pub cards: HashMap<String, CardDisplayState>,
    pub card_latest_run: HashMap<String, String>,
    pub abort_entries: HashMap<String, PinnedAbortEntry>,
    pub connection: ConnectionHealth,
    pub host_mode: HostModeState,
    pub host_resources: Option<HostResourcesSnapshot>,
    pub running_servers: Option<Vec<RunningServerItem>>,
    pub host_alert_snooze: HostAlertSnoozeStore,
    pub host_alert_menu_open: bool,
    pub deadline_ms: u64,
    #[cfg(test)]
    mutants: Model12Mutants,
}

impl Default for SurfaceState {
    fn default() -> Self {
        Self {
            cards: HashMap::new(),
            card_latest_run: HashMap::new(),
            abort_entries: HashMap::new(),
            connection: ConnectionHealth::default(),
            host_mode: HostModeState::default(),
            host_resources: None,
            running_servers: None,
            host_alert_snooze: HostAlertSnoozeStore::default(),
            host_alert_menu_open: false,
            deadline_ms: DEFAULT_ABORT_REQUEST_DEADLINE_MS,
            #[cfg(test)]
            mutants: Model12Mutants::default(),
        }
    }
}

pub fn convert_protocol_host_resources(
    snapshot: desk_protocol::HostResourcesSnapshot,
) -> HostResourcesSnapshot {
    let pressure_kind = snapshot.pressure_kind.map(|kind| match kind {
        desk_protocol::HostPressureKind::Cpu => HostPressureKind::Cpu,
        desk_protocol::HostPressureKind::Memory => HostPressureKind::Memory,
        desk_protocol::HostPressureKind::Disk => HostPressureKind::Disk,
    });
    HostResourcesSnapshot {
        host_name: snapshot.host_name,
        cpu_busy_ratio: snapshot.cpu_busy_ratio.map(|ratio| ratio as f32),
        overloaded: snapshot.overloaded,
        pressure_kind,
        memory_total_bytes: snapshot.memory_total_bytes,
        memory_used_bytes: snapshot.memory_used_bytes,
        disk_free_bytes: snapshot.disk_free_bytes,
        disk_low: snapshot.disk_low,
        waiting_tasks_count: Some(u64::from(snapshot.waiting_tasks_count)),
    }
}

pub fn convert_protocol_host_servers(
    servers: Vec<desk_protocol::HostLocalServer>,
) -> Vec<RunningServerItem> {
    servers
        .into_iter()
        .map(|server| RunningServerItem {
            host: server.host,
            port: server.port,
            url: server.url,
            label: server.label,
            source: match server.source {
                desk_protocol::HostServerSource::Project => ServerSourceKind::Project,
                desk_protocol::HostServerSource::Agent => ServerSourceKind::Agent,
                desk_protocol::HostServerSource::Host => ServerSourceKind::Host,
            },
            project_id: server.project_id,
        })
        .collect()
}

pub(crate) fn can_mutate_in_host(connected: bool, mode: HostMode) -> bool {
    connected && !matches!(mode, HostMode::Quarantine | HostMode::Adopting)
}

pub(crate) fn can_resume_bot_in_host(connected: bool, mode: HostMode, estop: bool) -> bool {
    can_mutate_in_host(connected, mode) && !estop && mode == HostMode::Normal
}

impl SurfaceState {
    pub fn observe_host_resources(&mut self, device_id: &str, now_ms: i64) {
        if !self.connection.connected {
            return;
        }
        let Some(snap) = self.host_resources.as_ref() else {
            return;
        };
        let kind = snap.pressure_kind.or(if snap.disk_low {
            Some(HostPressureKind::Disk)
        } else if snap.overloaded {
            Some(HostPressureKind::Cpu)
        } else {
            None
        });
        self.host_alert_snooze
            .observe(device_id, kind, snap.disk_low, now_ms);
    }

    pub fn set_host_resources(
        &mut self,
        device_id: &str,
        snapshot: Option<HostResourcesSnapshot>,
        now_ms: i64,
    ) {
        self.host_resources = snapshot;
        if self.host_resources.is_none() {
            self.running_servers = None;
            self.host_alert_menu_open = false;
        }
        self.observe_host_resources(device_id, now_ms);
    }

    pub fn set_running_servers(&mut self, servers: Option<Vec<RunningServerItem>>) {
        self.running_servers = servers;
    }

    pub fn host_alert_expiry_delay_ms(&self, device_id: &str, now_ms: i64) -> Option<u64> {
        self.host_alert_snooze
            .one_hour_expiry_delay_ms(device_id, now_ms)
    }

    pub fn snooze_host_alert_until_clear(&mut self, device_id: &str) -> bool {
        let Some(snap) = self.host_resources.as_ref() else {
            return false;
        };
        if snap.disk_low {
            return false;
        }
        let Some(kind) = snap
            .pressure_kind
            .or_else(|| snap.overloaded.then_some(HostPressureKind::Cpu))
        else {
            return false;
        };
        let hidden = self.host_alert_snooze.snooze_until_clear(device_id, kind);
        if hidden {
            self.host_alert_menu_open = false;
        }
        hidden
    }

    pub fn snooze_host_alert_for_hour(&mut self, device_id: &str, now_ms: i64) -> bool {
        let Some(snap) = self.host_resources.as_ref() else {
            return false;
        };
        if snap.disk_low {
            return false;
        }
        let Some(kind) = snap
            .pressure_kind
            .or_else(|| snap.overloaded.then_some(HostPressureKind::Cpu))
        else {
            return false;
        };
        let hidden = self
            .host_alert_snooze
            .snooze_for_hour(device_id, kind, now_ms);
        if hidden {
            self.host_alert_menu_open = false;
        }
        hidden
    }

    pub fn visible_host_resource_notice(
        &self,
        device_id: &str,
        now_ms: i64,
    ) -> Option<HostResourceNotice> {
        let snap = self.host_resources.as_ref()?;
        host_resource_notice_copy_for_device(
            snap,
            self.connection.connected,
            device_id,
            &self.host_alert_snooze,
            now_ms,
        )
    }

    #[cfg(test)]
    pub fn with_mutants(mutants: Model12Mutants) -> Self {
        Self {
            mutants,
            ..Self::default()
        }
    }

    fn flag_optimistic(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.optimistic
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn flag_eof_unknown(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.eof_unknown
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_code4_checks_pending(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.code4_checks_pending
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_board_aborting_effective_only(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.board_aborting_effective_only
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_code0_cancelled(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.code0_cancelled
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    fn flag_deadline(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.deadline
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_status_reread(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.status_reread
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_offline_demotes(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.offline_demotes
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    fn flag_pin_target(&self) -> bool {
        #[cfg(test)]
        {
            self.mutants.pin_target
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    /// Starts a new abort request with a pinned `(run | request_id)` target captured at click time.
    pub fn begin_abort(&mut self, card_key: &str, target: AbortTarget, now_ms: u64) {
        let banner = if !self.connection.connected {
            RequestBanner::Unknown {
                target: target.clone(),
                board_shows_no_marker: false,
            }
        } else if self.flag_optimistic() {
            RequestBanner::Accepted {
                target: target.clone(),
            }
        } else {
            RequestBanner::Requesting {
                target: target.clone(),
                started_at_ms: now_ms,
                deadline_ms: now_ms.saturating_add(self.deadline_ms),
            }
        };
        self.abort_entries.insert(
            card_key.to_string(),
            PinnedAbortEntry {
                card_key: card_key.to_string(),
                pinned_target: target,
                banner,
                want_cancel: true,
            },
        );
    }

    /// Retries a previously initiated abort using STRICTLY the pinned target (Model 12 R8).
    pub fn retry_abort(&mut self, card_key: &str, now_ms: u64) -> Option<AbortTarget> {
        let existing = self.abort_entries.get(card_key)?.clone();
        let target = if self.flag_pin_target() {
            existing.pinned_target.clone()
        } else if let Some(latest_run) = self.card_latest_run.get(card_key) {
            AbortTarget::Run {
                project: existing.pinned_target.project().to_string(),
                run: latest_run.clone(),
            }
        } else {
            existing.pinned_target.clone()
        };

        let next_banner = if !self.connection.connected {
            RequestBanner::Unknown {
                target: target.clone(),
                board_shows_no_marker: false,
            }
        } else {
            RequestBanner::Requesting {
                target: target.clone(),
                started_at_ms: now_ms,
                deadline_ms: now_ms.saturating_add(self.deadline_ms),
            }
        };

        if let Some(entry) = self.abort_entries.get_mut(card_key) {
            entry.banner = next_banner;
            entry.want_cancel = true;
        }
        Some(target)
    }

    /// Applies a classified `af abort` HTTP response without ever overwriting `CardDisplayState`.
    pub fn on_abort_response(&mut self, card_key: &str, outcome: AfAbortOutcome) {
        let code0_cancelled = self.flag_code0_cancelled();
        let code4_checks_pending = self.flag_code4_checks_pending();
        let eof_unknown = self.flag_eof_unknown();

        let Some(entry) = self.abort_entries.get_mut(card_key) else {
            return;
        };
        let target = entry.pinned_target.clone();
        match outcome {
            AfAbortOutcome::Exit0AlreadyDone => {
                if code0_cancelled {
                    entry.banner = RequestBanner::Accepted { target };
                    self.cards
                        .insert(card_key.to_string(), CardDisplayState::Cancelled);
                } else {
                    entry.banner = RequestBanner::None;
                }
            }
            AfAbortOutcome::Exit0Converged => {
                entry.banner = RequestBanner::Accepted { target };
                if code0_cancelled {
                    self.cards
                        .insert(card_key.to_string(), CardDisplayState::Cancelled);
                }
            }
            AfAbortOutcome::Exit4Durable => {
                entry.banner = RequestBanner::Accepted { target };
            }
            AfAbortOutcome::Exit4PendingDurability => {
                if code4_checks_pending {
                    entry.banner = RequestBanner::AbortingPendingDurability { target };
                } else {
                    entry.banner = RequestBanner::Accepted { target };
                }
            }
            AfAbortOutcome::Rejected(exit_code) => {
                entry.banner = RequestBanner::Rejected { target, exit_code };
            }
            AfAbortOutcome::UnknownOutcome => {
                if eof_unknown {
                    entry.banner = RequestBanner::Unknown {
                        target,
                        board_shows_no_marker: false,
                    };
                } else {
                    entry.banner = RequestBanner::Accepted { target };
                }
            }
        }
    }

    /// Advances request deadlines; expires unanswered `Requesting` banners to `Unknown` (Model 12 R4).
    pub fn on_tick(&mut self, now_ms: u64) {
        if !self.flag_deadline() {
            return;
        }
        for entry in self.abort_entries.values_mut() {
            if let RequestBanner::Requesting {
                target,
                deadline_ms,
                ..
            } = &entry.banner
                && now_ms >= *deadline_ms
            {
                entry.banner = RequestBanner::Unknown {
                    target: target.clone(),
                    board_shows_no_marker: false,
                };
            }
        }
    }

    /// Records a successful heartbeat ack and restores connected state.
    pub fn on_heartbeat_ok(&mut self, hms: impl Into<String>) {
        self.connection.connected = true;
        self.connection.reconnecting = false;
        self.connection.consecutive_missed_heartbeats = 0;
        self.connection.last_connected_at_hms = hms.into();
        self.connection.disconnect_reason = None;
    }

    /// Records a missed 5s heartbeat; 2 consecutive misses (<=15s) mark disconnected and demote pending banners.
    pub fn on_heartbeat_missed(&mut self) {
        self.connection.consecutive_missed_heartbeats = self
            .connection
            .consecutive_missed_heartbeats
            .saturating_add(1);
        if self.connection.consecutive_missed_heartbeats >= DISCONNECT_MISSED_HEARTBEATS_THRESHOLD {
            self.connection.connected = false;
            self.connection.reconnecting = false;
            self.connection.disconnect_reason = Some("heartbeat timeout".to_string());
            self.host_resources = None;
            self.running_servers = None;
            self.host_alert_menu_open = false;
            self.host_alert_snooze.reset_calm_window();
            self.demote_pending_durability_on_disconnect();
        }
    }

    /// Immediately marks disconnected on SSH tunnel exit or WS close and demotes pending durability banners.
    pub fn on_transport_closed(&mut self, reason: impl Into<String>) {
        self.connection.connected = false;
        self.connection.reconnecting = false;
        self.connection.disconnect_reason = Some(reason.into());
        self.host_mode.resume_in_flight = false;
        self.host_resources = None;
        self.running_servers = None;
        self.host_alert_menu_open = false;
        self.host_alert_snooze.reset_calm_window();
        self.demote_pending_durability_on_disconnect();
    }

    fn demote_pending_durability_on_disconnect(&mut self) {
        if !self.flag_offline_demotes() {
            return;
        }
        for entry in self.abort_entries.values_mut() {
            if let RequestBanner::AbortingPendingDurability { target } = &entry.banner {
                entry.banner = RequestBanner::Unknown {
                    target: target.clone(),
                    board_shows_no_marker: false,
                };
            }
        }
    }

    /// Applies an `af status --board` snapshot to card states and pinned abort banners (Model 12 R5).
    pub fn apply_board_snapshot(&mut self, af: &AfState) {
        if !self.flag_status_reread() {
            return;
        }

        let mut all_cards: Vec<&AfCard> = af.cards.iter().collect();
        for proj in &af.projects {
            for card in &proj.cards {
                all_cards.push(card);
            }
        }

        for card in &all_cards {
            self.cards.insert(
                card.key.clone(),
                CardDisplayState::from_card_state(&card.card_state),
            );
            if let Some(run) = &card.run {
                self.card_latest_run.insert(card.key.clone(), run.clone());
            }
        }

        let aborting_effective_only = self.flag_board_aborting_effective_only();

        for entry in self.abort_entries.values_mut() {
            let target = entry.pinned_target.clone();
            let resolved_state = resolve_pinned_target_state(af, &all_cards, &target);

            match resolved_state {
                PinnedTargetTruth::Cancelled => {
                    entry.banner = RequestBanner::Accepted { target };
                }
                PinnedTargetTruth::Done => {
                    if matches!(
                        entry.banner,
                        RequestBanner::Unknown { .. }
                            | RequestBanner::AbortingPendingDurability { .. }
                            | RequestBanner::Requesting { .. }
                    ) {
                        entry.banner = RequestBanner::None;
                    }
                }
                PinnedTargetTruth::Aborting => {
                    if !matches!(entry.banner, RequestBanner::Accepted { .. }) {
                        entry.banner = if aborting_effective_only {
                            RequestBanner::AbortingPendingDurability { target }
                        } else {
                            RequestBanner::Accepted { target }
                        };
                    }
                }
                PinnedTargetTruth::LiveNoMarker => match &entry.banner {
                    RequestBanner::AbortingPendingDurability { .. }
                    | RequestBanner::Unknown { .. } => {
                        entry.banner = RequestBanner::Unknown {
                            target,
                            board_shows_no_marker: true,
                        };
                    }
                    _ => {}
                },
                PinnedTargetTruth::NotFound => {}
            }
        }
    }

    pub fn forget_host_restart(&mut self) {
        self.host_mode.resume_in_flight = false;
        self.host_mode.resume_error = None;
        self.host_mode.folded = false;
        self.host_mode.restarting = false;
    }

    pub fn host_restart_accepted(&mut self, mode: HostMode) {
        self.set_host_mode(mode, self.host_mode.headless_host, None);
        self.host_mode.restarting = true;
    }

    pub fn host_reconnected(&mut self) -> bool {
        std::mem::replace(&mut self.host_mode.restarting, false)
    }

    pub fn set_snapshot_host_mode(&mut self, mode: HostMode, headless_host: bool) {
        if self.host_mode.restarting && mode == HostMode::BootHold {
            return;
        }
        self.host_mode.restarting = false;
        self.set_host_mode(mode, headless_host, None);
    }

    pub fn set_host_mode(&mut self, mode: HostMode, headless_host: bool, reason: Option<String>) {
        self.host_mode.restarting &= mode == HostMode::Normal;
        self.host_mode.mode = mode;
        self.host_mode.headless_host = headless_host;
        self.host_mode.can_resume = mode == HostMode::BootHold;
        self.host_mode.reason = reason;
        if mode != HostMode::BootHold {
            self.host_mode.resume_in_flight = false;
            self.host_mode.resume_error = None;
            self.host_mode.folded = false;
        }
    }

    pub fn can_mutate(&self) -> bool {
        can_mutate_in_host(self.connection.connected, self.host_mode.mode)
    }

    pub fn can_start_work(&self) -> bool {
        self.connection.connected && self.host_mode.mode == HostMode::Normal
    }

    pub fn can_abort(&self) -> bool {
        self.connection.connected
            && matches!(self.host_mode.mode, HostMode::Normal | HostMode::BootHold)
    }

    pub fn show_boot_hold_banner(&self) -> bool {
        self.host_mode.mode == HostMode::BootHold
    }

    pub fn show_quarantine_banner(&self) -> bool {
        matches!(
            self.host_mode.mode,
            HostMode::Quarantine | HostMode::Adopting
        )
    }

    #[cfg(test)]
    pub fn banner_for_card(&self, card_key: &str) -> Option<&RequestBanner> {
        self.abort_entries
            .get(card_key)
            .map(|e| &e.banner)
            .filter(|b| !matches!(b, RequestBanner::None))
    }

    pub fn active_banners(&self) -> Vec<&PinnedAbortEntry> {
        self.abort_entries
            .values()
            .filter(|e| !matches!(e.banner, RequestBanner::None))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinnedTargetTruth {
    Cancelled,
    Done,
    Aborting,
    LiveNoMarker,
    NotFound,
}

fn resolve_pinned_target_state(
    af: &AfState,
    all_cards: &[&AfCard],
    target: &AbortTarget,
) -> PinnedTargetTruth {
    match target {
        AbortTarget::Run { run, .. } => {
            if let Some(af_run) = af
                .runs
                .iter()
                .chain(af.projects.iter().flat_map(|p| p.runs.iter()))
                .find(|r| r.run == *run)
            {
                return classify_card_state_str(&af_run.card_state);
            }
            if let Some(card) = all_cards
                .iter()
                .find(|c| c.run.as_deref() == Some(run.as_str()))
            {
                return classify_card_state_str(&card.card_state);
            }
            PinnedTargetTruth::NotFound
        }
        AbortTarget::Request { request_id, .. } => {
            if let Some(req_row) = af
                .requests
                .iter()
                .chain(af.projects.iter().flat_map(|p| p.requests.iter()))
                .find(|r| r.request_id == *request_id)
            {
                if req_row.state.eq_ignore_ascii_case("cancelled") {
                    return PinnedTargetTruth::Cancelled;
                }
                if let Some(run_id) = req_row.run.as_deref()
                    && let Some(af_run) = af
                        .runs
                        .iter()
                        .chain(af.projects.iter().flat_map(|p| p.runs.iter()))
                        .find(|r| r.run == run_id)
                {
                    return classify_card_state_str(&af_run.card_state);
                }
            }
            if let Some(card) = all_cards
                .iter()
                .find(|c| c.request_id.as_deref() == Some(request_id.as_str()))
            {
                return classify_card_state_str(&card.card_state);
            }
            PinnedTargetTruth::NotFound
        }
    }
}

fn classify_card_state_str(raw: &str) -> PinnedTargetTruth {
    match raw.trim().to_ascii_uppercase().as_str() {
        "CANCELLED" => PinnedTargetTruth::Cancelled,
        "DONE" | "COMPLETED" => PinnedTargetTruth::Done,
        "ABORTING" => PinnedTargetTruth::Aborting,
        _ => PinnedTargetTruth::LiveNoMarker,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{AfProjectState, AfRequestRow, AfRun};

    fn run_target(run: &str) -> AbortTarget {
        AbortTarget::Run {
            project: "proj-1".to_string(),
            run: run.to_string(),
        }
    }

    fn af_state_with_card(card_key: &str, run: &str, card_state: &str) -> AfState {
        AfState {
            state_root: None,
            host_state_root: None,
            state_root_mismatch: None,
            state_root_warning: None,
            hold: None,
            scope: None,
            recovery: None,
            presets: None,
            unregistered_scopes: None,
            projects: vec![],
            cards: vec![AfCard {
                key: card_key.to_string(),
                origin: Some(card_key.to_string()),
                title: Some("Task".to_string()),
                provider: Some("claude".to_string()),
                host: None,
                request_id: None,
                run: Some(run.to_string()),
                card_state: card_state.to_string(),
                project: Some("proj-1".to_string()),
                refused: None,
                cleanup: None,
                aborting_since: None,
            }],
            runs: vec![AfRun {
                run: run.to_string(),
                project: Some("proj-1".to_string()),
                desired: None,
                card_state: card_state.to_string(),
                worktree: None,
                attempt: None,
                lock: None,
                cleanup: None,
                scope: None,
                actions: None,
                waiting: None,
                waiting_on: None,
                review: None,
            }],
            requests: vec![],
            attach: None,
        }
    }

    #[test]
    fn surface_state_r1_mutant_1_remote_optimistic() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1000);
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::Requesting { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            optimistic: true,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1000);
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Accepted { .. })
        ));
    }

    #[test]
    fn surface_state_r1_mutant_2_remote_eof_accept() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1000);
        s.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::Unknown { .. })
        ));
        assert!(
            !s.banner_for_card("card:1")
                .unwrap()
                .headline()
                .unwrap()
                .contains("미접수")
        );

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            eof_unknown: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1000);
        mutant.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Accepted { .. })
        ));
    }

    #[test]
    fn surface_state_r1_mutant_3_remote_code4_durable() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1000);
        s.on_abort_response("card:1", AfAbortOutcome::Exit4PendingDurability);
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::AbortingPendingDurability { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            code4_checks_pending: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1000);
        mutant.on_abort_response("card:1", AfAbortOutcome::Exit4PendingDurability);
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Accepted { .. })
        ));
    }

    #[test]
    fn surface_state_r1_mutant_4_remote_aborting_durable() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1000);
        s.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        s.apply_board_snapshot(&af_state_with_card("card:1", "run-1", "ABORTING"));
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::AbortingPendingDurability { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            board_aborting_effective_only: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1000);
        mutant.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        mutant.apply_board_snapshot(&af_state_with_card("card:1", "run-1", "ABORTING"));
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Accepted { .. })
        ));
    }

    #[test]
    fn surface_state_r2_mutant_5_remote_code0_cancelled() {
        let mut s = SurfaceState::default();
        s.cards.insert("card:1".to_string(), CardDisplayState::Live);
        s.begin_abort("card:1", run_target("run-1"), 1000);
        s.on_abort_response("card:1", AfAbortOutcome::Exit0AlreadyDone);
        assert_eq!(s.cards.get("card:1"), Some(&CardDisplayState::Live));
        assert!(s.banner_for_card("card:1").is_none());

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            code0_cancelled: true,
            ..Default::default()
        });
        mutant
            .cards
            .insert("card:1".to_string(), CardDisplayState::Live);
        mutant.begin_abort("card:1", run_target("run-1"), 1000);
        mutant.on_abort_response("card:1", AfAbortOutcome::Exit0AlreadyDone);
        assert_eq!(
            mutant.cards.get("card:1"),
            Some(&CardDisplayState::Cancelled)
        );
    }

    #[test]
    fn surface_state_r4_mutant_6_remote_no_deadline() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1_000);
        s.on_tick(13_000);
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::Unknown { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            deadline: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1_000);
        mutant.on_tick(100_000);
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Requesting { .. })
        ));
    }

    #[test]
    fn surface_state_r5_mutant_7_remote_no_reread() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1_000);
        s.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        s.apply_board_snapshot(&af_state_with_card("card:1", "run-1", "CANCELLED"));
        assert_eq!(s.cards.get("card:1"), Some(&CardDisplayState::Cancelled));
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::Accepted { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            status_reread: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1_000);
        mutant.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        mutant.apply_board_snapshot(&af_state_with_card("card:1", "run-1", "CANCELLED"));
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::Unknown { .. })
        ));
    }

    #[test]
    fn surface_state_r6_mutant_8_remote_no_demote() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1_000);
        s.on_abort_response("card:1", AfAbortOutcome::Exit4PendingDurability);
        s.on_transport_closed("ssh exited");
        assert!(matches!(
            s.banner_for_card("card:1"),
            Some(RequestBanner::Unknown { .. })
        ));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            offline_demotes: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1_000);
        mutant.on_abort_response("card:1", AfAbortOutcome::Exit4PendingDurability);
        mutant.on_transport_closed("ssh exited");
        assert!(matches!(
            mutant.banner_for_card("card:1"),
            Some(RequestBanner::AbortingPendingDurability { .. })
        ));
    }

    #[test]
    fn surface_state_r8_mutant_9_remote_retry_by_origin_and_two_client_race() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1_000);
        s.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        s.apply_board_snapshot(&af_state_with_card("card:1", "run-2", "WORKING"));
        let retry_target = s.retry_abort("card:1", 2_000).expect("retry target");
        assert_eq!(retry_target, run_target("run-1"));

        let mut mutant = SurfaceState::with_mutants(Model12Mutants {
            pin_target: false,
            ..Default::default()
        });
        mutant.begin_abort("card:1", run_target("run-1"), 1_000);
        mutant.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        mutant.apply_board_snapshot(&af_state_with_card("card:1", "run-2", "WORKING"));
        let bad_target = mutant.retry_abort("card:1", 2_000).expect("mutant target");
        assert_eq!(bad_target, run_target("run-2"));
    }

    #[test]
    fn surface_state_never_claims_unaccepted_and_shows_no_marker_hint_and_request_tombstone() {
        let mut s = SurfaceState::default();
        s.begin_abort("card:1", run_target("run-1"), 1_000);
        s.on_abort_response("card:1", AfAbortOutcome::UnknownOutcome);
        s.apply_board_snapshot(&af_state_with_card("card:1", "run-1", "WORKING"));
        let banner = s.banner_for_card("card:1").expect("banner");
        assert_eq!(
            banner,
            &RequestBanner::Unknown {
                target: run_target("run-1"),
                board_shows_no_marker: true,
            }
        );
        assert_eq!(banner.detail(), Some("지금은 표지가 없어요 · 다시 누르기"));
        assert!(!banner.headline().unwrap().contains("미접수"));

        let req_target = AbortTarget::Request {
            project: "proj-1".to_string(),
            request_id: "req-99".to_string(),
        };
        s.begin_abort("card:2", req_target.clone(), 1_000);
        s.on_abort_response("card:2", AfAbortOutcome::UnknownOutcome);
        let mut af = af_state_with_card("card:1", "run-1", "WORKING");
        af.projects.push(AfProjectState {
            id: "proj-1".to_string(),
            path: "/data/repos/p1".to_string(),
            kit: None,
            cards: vec![],
            runs: vec![],
            requests: vec![AfRequestRow {
                request_id: "req-99".to_string(),
                state: "cancelled".to_string(),
                origin: Some("card:2".to_string()),
                run: None,
            }],
            prs: None,
            capacity: None,
            hold: None,
            scope: None,
            recovery: None,
            state_root: None,
            state_root_mismatch: None,
        });
        s.apply_board_snapshot(&af);
        assert_eq!(
            s.banner_for_card("card:2"),
            Some(&RequestBanner::Accepted { target: req_target })
        );
    }

    #[test]
    fn an_old_snapshot_does_not_bring_the_hold_back_after_an_accepted_restart() {
        let mut s = SurfaceState::default();
        s.set_host_mode(HostMode::BootHold, true, None);
        s.host_restart_accepted(HostMode::Normal);

        s.set_snapshot_host_mode(HostMode::BootHold, true);
        s.set_host_mode(HostMode::Normal, true, None);
        s.set_snapshot_host_mode(HostMode::BootHold, true);
        assert_eq!(s.host_mode.mode, HostMode::Normal);

        s.set_host_mode(HostMode::BootHold, true, None);
        assert_eq!(s.host_mode.mode, HostMode::BootHold);
        assert!(s.host_mode.can_resume && !s.host_mode.restarting);

        s.host_restart_accepted(HostMode::Normal);
        s.set_snapshot_host_mode(HostMode::Normal, true);
        s.set_snapshot_host_mode(HostMode::BootHold, true);
        assert_eq!(s.host_mode.mode, HostMode::BootHold);
    }

    #[test]
    fn another_server_does_not_inherit_the_restart_of_the_one_before_it() {
        let mut s = SurfaceState::default();
        s.set_host_mode(HostMode::BootHold, true, None);
        s.host_mode.resume_in_flight = true;
        s.host_mode.resume_error = Some("the first server refused".to_string());
        s.host_mode.folded = true;

        s.forget_host_restart();
        s.set_host_mode(HostMode::BootHold, true, None);
        assert!(s.host_mode.can_resume && !s.host_mode.resume_in_flight);
        assert_eq!(s.host_mode.resume_error, None);
        assert!(!s.host_mode.folded);

        s.host_restart_accepted(HostMode::Normal);
        s.forget_host_restart();
        s.set_snapshot_host_mode(HostMode::BootHold, true);
        assert_eq!(s.host_mode.mode, HostMode::BootHold);
        assert!(!s.can_start_work());
    }

    #[test]
    fn post_reconnect_boot_hold_snapshot_is_applied_even_without_status_reply() {
        let mut s = SurfaceState::default();
        s.on_heartbeat_ok("12:00:00");
        s.set_host_mode(HostMode::BootHold, true, None);
        s.host_restart_accepted(HostMode::Normal);
        assert!(s.can_start_work());

        s.set_snapshot_host_mode(HostMode::BootHold, true);
        assert_eq!(s.host_mode.mode, HostMode::Normal);
        assert!(s.can_start_work());

        assert!(s.host_reconnected());
        assert!(!s.host_reconnected());
        assert!(!s.host_mode.restarting);

        s.set_snapshot_host_mode(HostMode::BootHold, true);
        assert_eq!(s.host_mode.mode, HostMode::BootHold);
        assert!(s.host_mode.can_resume);
        assert!(!s.can_start_work());
    }

    #[test]
    fn transport_close_clears_resume_in_flight_without_losing_restart_state() {
        let mut s = SurfaceState::default();
        s.set_host_mode(HostMode::BootHold, true, None);
        s.host_mode.resume_in_flight = true;
        s.on_transport_closed("tunnel exited");
        assert!(!s.host_mode.resume_in_flight);

        s.host_restart_accepted(HostMode::Normal);
        s.on_transport_closed("server restarting");
        assert!(!s.host_mode.resume_in_flight);
        assert!(s.host_mode.restarting);
    }

    #[test]
    fn surface_state_heartbeat_two_misses_disconnects_and_boot_hold_gates_start_only() {
        let mut s = SurfaceState::default();
        s.on_heartbeat_ok("09:41:12");
        assert!(s.can_mutate());
        assert!(s.can_start_work());
        assert!(s.connection.disconnect_banner_text().is_none());

        s.set_host_mode(HostMode::BootHold, true, None);
        assert!(s.show_boot_hold_banner());
        assert!(!s.can_start_work());
        assert!(s.can_abort());
        s.host_mode.folded = true;
        s.set_host_mode(HostMode::BootHold, true, None);
        assert!(s.host_mode.folded);

        s.set_host_mode(
            HostMode::Quarantine,
            true,
            Some("volume mismatch".to_string()),
        );
        assert!(s.show_quarantine_banner());
        assert!(!s.host_mode.folded);
        assert!(!s.can_mutate());
        assert!(!s.can_abort());

        s.set_host_mode(HostMode::Normal, true, None);
        s.on_heartbeat_missed();
        assert!(s.connection.connected);
        s.on_heartbeat_missed();
        assert!(!s.connection.connected);
        assert!(!s.can_mutate());
        assert_eq!(
            s.connection.disconnect_banner_text().as_deref(),
            Some("연결이 끊겼어요 · 09:41까지 받음")
        );
    }

    #[test]
    fn surface_state_host_pressure_snooze_forbids_disk_low_and_reshows_on_kind_change() {
        let mut s = SurfaceState::default();
        let cpu = HostResourcesSnapshot {
            host_name: Some("작업실".into()),
            cpu_busy_ratio: Some(0.95),
            overloaded: true,
            pressure_kind: Some(HostPressureKind::Cpu),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: Some(2),
        };
        s.set_host_resources("dev-a", Some(cpu.clone()), 1_000);
        assert!(s.visible_host_resource_notice("dev-a", 1_000).is_some());
        assert!(s.snooze_host_alert_for_hour("dev-a", 1_000));
        assert!(s.visible_host_resource_notice("dev-a", 2_000).is_none());
        assert!(s.visible_host_resource_notice("dev-b", 2_000).is_some());

        let mem = HostResourcesSnapshot {
            pressure_kind: Some(HostPressureKind::Memory),
            memory_total_bytes: Some(32 * 1024_u64.pow(3)),
            memory_used_bytes: Some(30 * 1024_u64.pow(3)),
            ..cpu.clone()
        };
        s.set_host_resources("dev-a", Some(mem), 3_000);
        assert!(s.visible_host_resource_notice("dev-a", 3_000).is_some());

        let disk = HostResourcesSnapshot {
            pressure_kind: Some(HostPressureKind::Disk),
            disk_low: true,
            disk_free_bytes: Some(2_000_000_000),
            ..cpu.clone()
        };
        s.set_host_resources("dev-a", Some(disk), 4_000);
        assert!(!s.snooze_host_alert_until_clear("dev-a"));
        assert!(!s.snooze_host_alert_for_hour("dev-a", 4_000));
        assert!(s.visible_host_resource_notice("dev-a", 4_000).is_some());

        let proto = desk_protocol::HostResourcesSnapshot {
            host_name: Some("작업실".into()),
            cpu_cores: 8,
            load_avg_1m: Some(12.0),
            cpu_busy_ratio: Some(0.95),
            overloaded: true,
            pressure_kind: Some(desk_protocol::HostPressureKind::Cpu),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_total_bytes: None,
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: 3,
            sampled_at: "2026-12-27T08:00:00Z".into(),
        };
        let converted = convert_protocol_host_resources(proto);
        s.set_host_resources("dev-proto", Some(converted), 10_000);
        let notice = s
            .visible_host_resource_notice("dev-proto", 10_000)
            .expect("converted notice");
        assert_eq!(notice.kind, HostPressureKind::Cpu);
        assert!(notice.metrics.contains("CPU 95%"));
        assert!(s.snooze_host_alert_for_hour("dev-proto", 10_000));
        assert_eq!(
            s.host_alert_expiry_delay_ms("dev-proto", 10_000),
            Some(desk_ui_kit::nara::HOST_ALERT_HOUR_MS as u64)
        );
        assert!(
            s.visible_host_resource_notice("dev-proto", 10_500)
                .is_none()
        );
        let expired_at = 10_000 + desk_ui_kit::nara::HOST_ALERT_HOUR_MS;
        assert!(
            s.visible_host_resource_notice("dev-proto", expired_at)
                .is_some()
        );
        let converted_servers =
            convert_protocol_host_servers(vec![desk_protocol::HostLocalServer {
                port: 5173,
                host: "127.0.0.1".into(),
                url: "http://127.0.0.1:5173".into(),
                label: "vite".into(),
                source: desk_protocol::HostServerSource::Project,
                project_id: Some("proj-1".into()),
            }]);
        assert_eq!(converted_servers[0].source, ServerSourceKind::Project);
        s.set_running_servers(Some(converted_servers));
        assert_eq!(s.running_servers.as_ref().map(Vec::len), Some(1));
        s.on_transport_closed("offline");
        assert!(s.running_servers.is_none());
        assert!(s.host_resources.is_none());
        assert!(!s.host_alert_menu_open);
        assert!(
            s.visible_host_resource_notice("dev-proto", expired_at)
                .is_none()
        );

        let mut offline_snooze = SurfaceState::default();
        offline_snooze.set_host_resources("dev-off", Some(cpu.clone()), 1_000);
        assert!(offline_snooze.snooze_host_alert_until_clear("dev-off"));
        offline_snooze.set_host_resources("dev-off", None, 2_000);
        offline_snooze
            .host_alert_snooze
            .observe("dev-off", None, false, 2_000);
        offline_snooze.on_heartbeat_missed();
        offline_snooze.on_heartbeat_missed();
        assert!(!offline_snooze.connection.connected);
        assert!(offline_snooze.host_resources.is_none());
        let after_five_mins = 2_000 + desk_ui_kit::nara::HOST_ALERT_CLEAR_HOLD_MS + 120_000;
        offline_snooze.observe_host_resources("dev-off", after_five_mins);
        offline_snooze.on_heartbeat_ok("12:05:00");
        offline_snooze.set_host_resources("dev-off", Some(cpu), after_five_mins);
        assert!(
            offline_snooze
                .visible_host_resource_notice("dev-off", after_five_mins)
                .is_none()
        );
    }
}
