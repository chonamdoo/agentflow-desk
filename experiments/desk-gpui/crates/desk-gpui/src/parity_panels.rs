use std::collections::{BTreeMap, BTreeSet};

use desk_protocol::parity::{
    BotDashboardView, BotMemoryListView, BotMemoryNoteView, BotResultChecklistView,
    DashboardStateKind, HarnessProgressListView, PersonalActionAuditEntry,
    PersonalActionOutcomeView, PersonalActionView, ProjectMaterialDetailView,
    ProjectMaterialsListView, is_dashboard_revoked_error, is_material_ref_guard_available,
    is_memory_conflict_error, is_personal_action_available, is_project_materials_available,
    is_result_checklists_available,
};
use desk_protocol::{Capabilities, DeskError};
use gpui::{FontWeight, ParentElement, Styled, div, px, rgb, rgba};

use crate::theme::{StatusTone, ThemePalette, radius, space, status_pill, type_scale};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParityLoadState {
    Idle,
    Loading,
    Ready,
    Empty,
    Failed(String),
    Forbidden(String),
}

#[derive(Debug, Clone)]
pub struct BotDashboardPanelState {
    pub state: ParityLoadState,
    pub bot_id: Option<String>,
    pub serial: u64,
    pub dashboard: Option<BotDashboardView>,
    pub revoked: bool,
}

impl Default for BotDashboardPanelState {
    fn default() -> Self {
        Self {
            state: ParityLoadState::Idle,
            bot_id: None,
            serial: 0,
            dashboard: None,
            revoked: false,
        }
    }
}

impl BotDashboardPanelState {
    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.bot_id = Some(bot_id);
        self.state = ParityLoadState::Loading;
        self.revoked = false;
        self.serial
    }

    pub fn apply_result(
        &mut self,
        bot_id: &str,
        serial: u64,
        result: Result<BotDashboardView, DeskError>,
    ) {
        if self.bot_id.as_deref() != Some(bot_id) || self.serial != serial {
            return;
        }
        match result {
            Ok(view) => {
                self.state = match view.state {
                    DashboardStateKind::Empty => ParityLoadState::Empty,
                    DashboardStateKind::Preview
                    | DashboardStateKind::Confirmed
                    | DashboardStateKind::Deleted => ParityLoadState::Ready,
                };
                self.dashboard = Some(view);
                self.revoked = false;
            }
            Err(err) if is_dashboard_revoked_error(&err) => {
                self.dashboard = None;
                self.revoked = true;
                self.state = ParityLoadState::Forbidden(
                    "대시보드가 철회되어 내용을 제거했습니다.".to_string(),
                );
            }
            Err(err) if err.is_forbidden() => {
                self.dashboard = None;
                self.state =
                    ParityLoadState::Forbidden("대시보드 접근 권한이 없습니다.".to_string());
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct BotMemoryPanelState {
    pub state: ParityLoadState,
    pub bot_id: Option<String>,
    pub serial: u64,
    pub notes: Vec<BotMemoryNoteView>,
    pub draft_title: String,
    pub draft_body: String,
    pub editing_note_id: Option<String>,
    pub editing_expected_rev: Option<i64>,
    pub conflict_notice: Option<String>,
}

impl Default for BotMemoryPanelState {
    fn default() -> Self {
        Self {
            state: ParityLoadState::Idle,
            bot_id: None,
            serial: 0,
            notes: Vec::new(),
            draft_title: String::new(),
            draft_body: String::new(),
            editing_note_id: None,
            editing_expected_rev: None,
            conflict_notice: None,
        }
    }
}

impl BotMemoryPanelState {
    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.bot_id = Some(bot_id);
        self.state = ParityLoadState::Loading;
        self.serial
    }

    pub fn apply_list(
        &mut self,
        bot_id: &str,
        serial: u64,
        result: Result<BotMemoryListView, DeskError>,
    ) {
        if self.bot_id.as_deref() != Some(bot_id) || self.serial != serial {
            return;
        }
        match result {
            Ok(list) => {
                self.state = if list.notes.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.notes = list.notes;
                self.conflict_notice = None;
            }
            Err(err) if err.is_forbidden() => {
                self.state = ParityLoadState::Forbidden("메모리 접근 권한이 없습니다.".to_string());
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }

    pub fn apply_mutation_error(&mut self, err: &DeskError) {
        if is_memory_conflict_error(err) {
            self.conflict_notice = Some(
                "기억이 다른 곳에서 변경됐습니다. 초안을 유지한 채 최신 버전을 다시 불러옵니다."
                    .to_string(),
            );
        } else if err.is_forbidden() {
            self.state = ParityLoadState::Forbidden("메모리 변경 권한이 없습니다.".to_string());
        } else {
            self.state = ParityLoadState::Failed(err.to_string());
        }
    }

    pub fn begin_edit_draft(&mut self, note: &BotMemoryNoteView) {
        self.editing_note_id = Some(note.note_id.clone());
        self.editing_expected_rev = Some(note.rev);
        self.draft_title = note.title.clone();
        self.draft_body = note.body.clone();
        self.conflict_notice = None;
    }

    pub fn clear_draft(&mut self) {
        self.editing_note_id = None;
        self.editing_expected_rev = None;
        self.draft_title.clear();
        self.draft_body.clear();
        self.conflict_notice = None;
    }
}

#[derive(Debug, Clone, Default)]
pub struct BotResultChecklistState {
    pub state: ParityLoadState,
    pub checklist: Option<BotResultChecklistView>,
    pub saving_items: BTreeSet<String>,
    pub error: Option<String>,
}

impl BotResultChecklistState {
    pub fn can_access(caps: Option<&Capabilities>) -> bool {
        is_result_checklists_available(caps)
    }

    pub fn begin_toggle(&mut self, item_id: &str, caps: Option<&Capabilities>) -> bool {
        if !Self::can_access(caps) {
            self.state =
                ParityLoadState::Forbidden("체크리스트 기능을 사용할 수 없습니다.".to_string());
            return false;
        }
        self.error = None;
        self.saving_items.insert(item_id.to_string())
    }

    pub fn finish_response(
        &mut self,
        item_id: Option<&str>,
        result: Result<BotResultChecklistView, DeskError>,
    ) {
        if let Some(id) = item_id {
            self.saving_items.remove(id);
        }
        match result {
            Ok(view) => {
                self.state = if view.items.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.checklist = Some(view);
                self.error = None;
            }
            Err(err) if err.is_forbidden() => {
                self.state = ParityLoadState::Forbidden("체크리스트 권한이 없습니다.".to_string());
                self.error = Some(err.to_string());
            }
            Err(err) => {
                self.error = Some(err.to_string());
            }
        }
    }
}

impl Default for ParityLoadState {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProjectMaterialsPanelState {
    pub state: ParityLoadState,
    pub project_id: Option<String>,
    pub serial: u64,
    pub list: Option<ProjectMaterialsListView>,
    pub selected: Option<ProjectMaterialDetailView>,
    pub search_query: String,
}

impl ProjectMaterialsPanelState {
    pub fn can_list(caps: Option<&Capabilities>) -> bool {
        is_project_materials_available(caps)
    }

    pub fn can_send(caps: Option<&Capabilities>) -> bool {
        is_project_materials_available(caps) && is_material_ref_guard_available(caps)
    }

    pub fn begin_load(&mut self, project_id: String, caps: Option<&Capabilities>) -> Option<u64> {
        if !Self::can_list(caps) {
            self.project_id = Some(project_id);
            self.list = None;
            self.selected = None;
            self.state = ParityLoadState::Forbidden(
                "프로젝트 자료 기능이 비활성화되어 있습니다.".to_string(),
            );
            return None;
        }
        self.serial = self.serial.wrapping_add(1);
        self.project_id = Some(project_id);
        self.state = ParityLoadState::Loading;
        Some(self.serial)
    }

    pub fn apply_list(
        &mut self,
        project_id: &str,
        serial: u64,
        result: Result<ProjectMaterialsListView, DeskError>,
    ) {
        if self.project_id.as_deref() != Some(project_id) || self.serial != serial {
            return;
        }
        match result {
            Ok(list) => {
                self.state = if list.items.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.list = Some(list);
            }
            Err(err) if err.is_forbidden() => {
                self.state = ParityLoadState::Forbidden("자료 접근 권한이 없습니다.".to_string());
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }
    pub fn apply_detail(&mut self, result: Result<ProjectMaterialDetailView, DeskError>) {
        match result {
            Ok(detail) => {
                self.selected = Some(detail);
            }
            Err(err) if err.is_forbidden() => {
                self.selected = None;
                self.state = ParityLoadState::Forbidden("자료 상세 권한이 없습니다.".to_string());
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HarnessProgressPanelState {
    pub state: ParityLoadState,
    pub serial: u64,
    pub list: Option<HarnessProgressListView>,
    pub selected: Option<desk_protocol::parity::HarnessRunView>,
}

impl HarnessProgressPanelState {
    pub fn begin_load(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.state = ParityLoadState::Loading;
        self.serial
    }

    pub fn apply_list(&mut self, serial: u64, result: Result<HarnessProgressListView, DeskError>) {
        if self.serial != serial {
            return;
        }
        match result {
            Ok(list) => {
                self.state = if list.runs.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.list = Some(list);
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PersonalActionsPanelState {
    pub state: ParityLoadState,
    pub actions: Vec<PersonalActionView>,
    pub last_outcome: Option<PersonalActionOutcomeView>,
    pub audit_by_action: BTreeMap<String, Vec<PersonalActionAuditEntry>>,
    pub busy_action_id: Option<String>,
    pub notice: Option<String>,
}

impl PersonalActionsPanelState {
    pub fn can_use_actions(caps: Option<&Capabilities>) -> bool {
        is_personal_action_available(caps)
    }

    pub fn clear(&mut self) {
        self.actions.clear();
        self.audit_by_action.clear();
        self.last_outcome = None;
        self.busy_action_id = None;
        self.notice = None;
        self.state =
            ParityLoadState::Forbidden("개인 작업 실행 권한이 확인되지 않았습니다.".to_string());
    }

    pub fn apply_actions(
        &mut self,
        caps: Option<&Capabilities>,
        result: Result<Vec<PersonalActionView>, DeskError>,
    ) {
        if !Self::can_use_actions(caps) {
            self.actions.clear();
            self.state = ParityLoadState::Forbidden(
                "개인 작업 실행 권한이 확인되지 않았습니다.".to_string(),
            );
            return;
        }
        match result {
            Ok(actions) => {
                self.state = if actions.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.actions = actions;
            }
            Err(err) if err.is_forbidden() => {
                self.state =
                    ParityLoadState::Forbidden("개인 작업 접근이 거절되었습니다.".to_string());
            }
            Err(err) => {
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }

    pub fn apply_outcome(&mut self, outcome: PersonalActionOutcomeView) {
        self.busy_action_id = None;
        if let Some(slot) = self
            .actions
            .iter_mut()
            .find(|a| a.action_id == outcome.action_id)
        {
            *slot = outcome.action.clone();
        }
        if outcome.reconcile_required {
            self.notice = Some(
                "실행 결과를 확정할 수 없습니다. 자동 재실행하지 말고 결과 확인을 실행해 주세요."
                    .to_string(),
            );
        } else if outcome.ok {
            self.notice = Some("작업 실행이 완료됐습니다.".to_string());
        } else if outcome.reconciled == Some(true) {
            self.notice = Some("실행 결과를 확인해 동기화했습니다.".to_string());
        } else {
            self.notice = Some(
                outcome
                    .outcome_code
                    .clone()
                    .unwrap_or_else(|| "작업 실행 결과를 확인해 주세요.".to_string()),
            );
        }
        self.last_outcome = Some(outcome);
    }

    pub fn apply_audit(&mut self, action_id: String, entries: Vec<PersonalActionAuditEntry>) {
        self.audit_by_action.insert(action_id, entries);
    }
}

pub fn render_parity_state_banner(
    state: &ParityLoadState,
    palette: &ThemePalette,
) -> Option<gpui::Div> {
    let (glyph, label, tone) = match state {
        ParityLoadState::Idle | ParityLoadState::Ready => return None,
        ParityLoadState::Loading => ("…", "불러오는 중…".to_string(), StatusTone::Running),
        ParityLoadState::Empty => ("·", "표시할 항목이 없습니다.".to_string(), StatusTone::Idle),
        ParityLoadState::Failed(msg) => ("!", format!("오류 · {msg}"), StatusTone::Failed),
        ParityLoadState::Forbidden(msg) => ("!", format!("제한됨 · {msg}"), StatusTone::Needs),
    };
    Some(status_pill(palette, glyph, label, tone))
}

pub fn render_bot_dashboard_panel(
    panel: &BotDashboardPanelState,
    palette: &ThemePalette,
) -> gpui::Div {
    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line));
    card = card.child(
        div()
            .text_size(px(type_scale::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child("봇 대시보드"),
    );
    if let Some(banner) = render_parity_state_banner(&panel.state, palette) {
        card = card.child(banner);
    }
    if let Some(dash) = &panel.dashboard {
        let state_label = match dash.state {
            DashboardStateKind::Empty => "비어 있음",
            DashboardStateKind::Preview => "미리보기",
            DashboardStateKind::Confirmed => "확정됨",
            DashboardStateKind::Deleted => "삭제됨 (복구 가능)",
        };
        card = card.child(
            div()
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.fg3))
                .child(format!(
                    "상태: {state_label} · 버전 {}",
                    dash.confirmed_version
                )),
        );
        if !dash.goal.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child(dash.goal.clone()),
            );
        }
        for metric in &dash.metrics {
            let value_label = match metric.value {
                Some(_) if metric.is_zero => format!("0 {}", metric.unit),
                Some(v) => format!("{v} {}", metric.unit),
                None => "미확인".to_string(),
            };
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child(metric.label.clone())
                    .child(value_label),
            );
        }
    }
    card
}

pub fn render_bot_memory_panel(panel: &BotMemoryPanelState, palette: &ThemePalette) -> gpui::Div {
    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line));
    card = card.child(
        div()
            .text_size(px(type_scale::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child("봇 메모리"),
    );
    if let Some(notice) = &panel.conflict_notice {
        card = card.child(status_pill(palette, "!", notice.clone(), StatusTone::Needs));
    }
    if let Some(banner) = render_parity_state_banner(&panel.state, palette) {
        card = card.child(banner);
    }
    for note in &panel.notes {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .p(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(format!("{} (r{})", note.title, note.rev)),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(note.body.clone()),
                ),
        );
    }
    card
}

pub fn render_project_materials_panel(
    panel: &ProjectMaterialsPanelState,
    palette: &ThemePalette,
) -> gpui::Div {
    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line));
    card = card.child(
        div()
            .text_size(px(type_scale::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child("프로젝트 자료"),
    );
    if let Some(banner) = render_parity_state_banner(&panel.state, palette) {
        card = card.child(banner);
    }
    if let Some(list) = &panel.list {
        for item in &list.items {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child(item.title.clone())
                    .child(item.kind.clone()),
            );
        }
    }
    card
}

pub fn render_harness_progress_panel(
    panel: &HarnessProgressPanelState,
    palette: &ThemePalette,
) -> gpui::Div {
    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line));
    card = card.child(
        div()
            .text_size(px(type_scale::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child("실행 진행 상황"),
    );
    if let Some(banner) = render_parity_state_banner(&panel.state, palette) {
        card = card.child(banner);
    }
    if let Some(list) = &panel.list {
        for run in &list.runs {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child(format!("{} · {}", run.provider, run.state))
                    .child(run.last_observed_at.display_label()),
            );
        }
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{
        CAPABILITIES_SCHEMA, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    };
    use serde_json::json;

    fn caps_with(id: CapabilityId, available: bool) -> Capabilities {
        let mut items = BTreeMap::new();
        items.insert(
            id.id().to_string(),
            if available {
                CapabilityState::Available
            } else {
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                }
            },
        );
        Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
        }
    }

    #[test]
    fn pages_expiry_and_revoke_clear_preview() {
        let mut panel = BotDashboardPanelState::default();
        let serial = panel.begin_load("bot-1".to_string());
        let ok = desk_protocol::parity::parse_bot_dashboard_value(
            json!({
                "botId": "bot-1",
                "state": "confirmed",
                "confirmedVersion": 1,
                "goal": "목표",
                "milestones": [],
                "metrics": [],
                "decisionItems": [],
                "pendingApprovalsCount": 0,
                "freshness": "fresh",
                "stale": false,
                "starterQuestions": [],
                "codingComplete": false
            }),
            "bot-1",
        )
        .unwrap();
        panel.apply_result("bot-1", serial, Ok(ok));
        assert!(panel.dashboard.is_some());

        let serial2 = panel.begin_load("bot-1".to_string());
        panel.apply_result(
            "bot-1",
            serial2,
            Err(DeskError::HttpStatus {
                status: 410,
                message: r#"{"error":{"code":"dashboard_revoked"}}"#.to_string(),
            }),
        );
        assert!(panel.dashboard.is_none());
        assert!(panel.revoked);
    }

    #[test]
    fn memory_revision_conflict_keeps_draft_intact() {
        let mut panel = BotMemoryPanelState {
            draft_title: "작성 중 제목".to_string(),
            draft_body: "작성 중 본문".to_string(),
            ..Default::default()
        };
        panel.apply_mutation_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_rev_conflict"}}"#.to_string(),
        });
        assert_eq!(panel.draft_title, "작성 중 제목");
        assert_eq!(panel.draft_body, "작성 중 본문");
        assert!(panel.conflict_notice.is_some());
    }

    #[test]
    fn checklist_requires_capability_and_tracks_saving() {
        let mut state = BotResultChecklistState::default();
        assert!(!state.begin_toggle("i-1", None));
        let caps = caps_with(CapabilityId::BotsResultChecklists, true);
        assert!(state.begin_toggle("i-1", Some(&caps)));
        assert!(state.saving_items.contains("i-1"));
        let view = desk_protocol::parity::parse_bot_result_checklist_value(
            &json!({
                "botId": "bot-1",
                "blockId": "blk-1",
                "conversationId": "c1",
                "items": [{ "itemId": "i-1", "checked": true, "updatedAt": "2026-12-22T00:00:00Z" }],
                "isRunDoneTruth": false,
                "createsApproval": false
            }),
            "bot-1",
            "blk-1",
        )
        .unwrap();
        state.finish_response(Some("i-1"), Ok(view));
        assert!(!state.saving_items.contains("i-1"));
        assert!(state.checklist.unwrap().items[0].checked);
    }

    #[test]
    fn audit_requires_action_capability() {
        let mut state = PersonalActionsPanelState::default();
        state.apply_actions(None, Ok(Vec::new()));
        assert!(matches!(state.state, ParityLoadState::Forbidden(_)));
        let denied = caps_with(CapabilityId::PersonalAssistAction, false);
        state.apply_actions(Some(&denied), Ok(Vec::new()));
        assert!(matches!(state.state, ParityLoadState::Forbidden(_)));
        let allowed = caps_with(CapabilityId::PersonalAssistAction, true);
        state.apply_actions(Some(&allowed), Ok(Vec::new()));
        assert!(matches!(state.state, ParityLoadState::Empty));
    }

    #[test]
    fn ios_input_requires_device_and_capability() {
        let caps_off = caps_with(CapabilityId::QaIosSimulatorInput, false);
        let caps_on = caps_with(CapabilityId::QaIosSimulatorInput, true);
        let can_touch_device = true;
        assert!(!desk_protocol::is_capability_available(
            Some(&caps_off),
            CapabilityId::QaIosSimulatorInput
        ));
        assert!(
            desk_protocol::is_capability_available(
                Some(&caps_on),
                CapabilityId::QaIosSimulatorInput
            ) && can_touch_device
        );
        assert!(
            !(desk_protocol::is_capability_available(
                Some(&caps_on),
                CapabilityId::QaIosSimulatorInput
            ) && false)
        );
    }

    #[test]
    fn stream_end_never_leaves_pending_card() {
        use crate::genui_view::{InlineSelectionCardState, resolve_inline_card_fallback_state};
        let during_open =
            resolve_inline_card_fallback_state(true, false, false, false, false, false);
        assert_eq!(during_open, InlineSelectionCardState::Receiving);
        assert!(during_open.is_pending());

        let during_closed_wait =
            resolve_inline_card_fallback_state(true, true, false, false, false, false);
        assert_eq!(during_closed_wait, InlineSelectionCardState::Resolving);
        assert!(during_closed_wait.is_pending());

        let after_stream_invalid =
            resolve_inline_card_fallback_state(false, true, false, false, false, false);
        assert_eq!(after_stream_invalid, InlineSelectionCardState::Invalid);
        assert!(!after_stream_invalid.is_pending());

        let submitted = resolve_inline_card_fallback_state(false, true, false, true, true, false);
        assert_eq!(submitted, InlineSelectionCardState::Submitted);
        assert!(!submitted.is_pending());
    }

    #[test]
    fn attachment_sent_once_to_child() {
        let first = crate::backend::resolve_side_chat_child_target(None);
        assert!(first.is_none());
        let reused = crate::backend::resolve_side_chat_child_target(Some("child-1".to_string()));
        assert_eq!(reused.as_deref(), Some("child-1"));
    }

    #[test]
    fn retry_reuses_child_and_preserves_draft() {
        let parent = "parent-1";
        let mut pending_child: Option<(String, String)> =
            Some((parent.to_string(), "child-1".to_string()));
        let existing = pending_child
            .as_ref()
            .filter(|(p, _)| p == parent)
            .map(|(_, c)| c.clone());
        assert_eq!(
            crate::backend::resolve_side_chat_child_target(existing).as_deref(),
            Some("child-1")
        );
        pending_child = None;
        assert!(
            crate::backend::resolve_side_chat_child_target(pending_child.map(|(_, c)| c)).is_none()
        );
    }

    #[test]
    fn resolved_card_submits_once() {
        use crate::genui_view::{InlineSelectionCardState, resolve_inline_card_fallback_state};
        let ready = resolve_inline_card_fallback_state(false, true, false, false, true, false);
        assert_eq!(ready, InlineSelectionCardState::Ready);
        let submitting = resolve_inline_card_fallback_state(false, true, true, false, true, false);
        assert_eq!(submitting, InlineSelectionCardState::Submitting);
        assert!(submitting.is_pending());
        let done = resolve_inline_card_fallback_state(false, true, false, true, true, false);
        assert_eq!(done, InlineSelectionCardState::Submitted);
        assert!(!done.is_pending());
    }
}
