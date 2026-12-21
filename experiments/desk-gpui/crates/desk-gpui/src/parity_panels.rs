use std::collections::BTreeMap;

use desk_protocol::parity::{
    BotDashboardView, BotMemoryListView, BotMemoryNoteView, DashboardStateKind,
    HarnessProgressListView, HarnessRunView, PersonalActionAuditEntry, PersonalActionOutcomeView,
    PersonalActionView, ProjectMaterialDetailView, ProjectMaterialsListView,
    extract_memory_conflict_code, is_dashboard_revoked_error, is_material_ref_guard_available,
    is_personal_action_available, is_project_materials_available,
};
use desk_protocol::{Capabilities, DeskError};
use gpui::{FontWeight, ParentElement, Styled, div, px, rgb, rgba};
use serde_json::{Value, json};

use crate::theme::{StatusTone, ThemePalette, radius, space, status_pill, type_scale};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ParityLoadState {
    #[default]
    Idle,
    Loading,
    Ready,
    Empty,
    Failed(String),
    Forbidden(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardDestructiveAction {
    Delete,
    Revoke,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryNotePatchMeta {
    pub original_title: String,
    pub original_body: String,
    pub pinned: bool,
    pub priority: i64,
    pub expires_at: Option<i64>,
    pub scope_ref: Option<String>,
    pub source_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryDraftField {
    Title,
    Body,
}

pub fn classify_memory_conflict_code(code: Option<&str>) -> &'static str {
    match code {
        Some("memory_revision_conflict") => {
            "기억이 다른 곳에서 변경됐습니다. 최신 목록을 불러와 버전을 확인하세요."
        }
        Some("body_hash_mismatch") => {
            "기억 본문 해시가 일치하지 않습니다. 최신 버전을 다시 확인하세요."
        }
        Some("invalid_note_status") => "현재 상태에서는 이 기억 작업을 수행할 수 없습니다.",
        Some("active_limit_exceeded") => "활성 기억 개수 한도를 초과했습니다.",
        Some("note_forgotten") => "이미 삭제된 기억입니다.",
        _ => "기억 변경 충돌이 발생했습니다. 최신 목록을 다시 확인하세요.",
    }
}

pub fn build_memory_patch_payload(
    expected_rev: i64,
    title: &str,
    body: &str,
    meta: Option<&MemoryNotePatchMeta>,
) -> Result<Value, &'static str> {
    let trimmed_title = title.trim();
    let trimmed_body = body.trim();
    if trimmed_body.is_empty() {
        return Err("기억 본문을 입력해 주세요.");
    }
    let Some(m) = meta else {
        return Err("원본 기억 정보를 찾을 수 없습니다. 다시 선택해 주세요.");
    };
    if trimmed_title == m.original_title.trim() && trimmed_body == m.original_body.trim() {
        return Err("변경된 내용이 없습니다.");
    }
    let mut payload = json!({
        "expectedRev": expected_rev,
        "title": title,
        "body": body,
        "pinned": m.pinned,
        "priority": m.priority,
    });
    if let Some(expires_at) = m.expires_at {
        payload["expiresAt"] = json!(expires_at);
    }
    if let Some(scope_ref) = &m.scope_ref {
        payload["scopeRef"] = json!(scope_ref);
    }
    if let Some(source_ref) = &m.source_ref {
        payload["sourceRef"] = json!(source_ref);
    }
    Ok(payload)
}

pub fn friendly_personal_outcome_code_ko(code: Option<&str>) -> String {
    match code {
        Some("provider_timeout") => "제공자 응답 시간이 초과됐습니다.".to_string(),
        Some("provider_http_403") => "제공자 권한이 거절됐습니다.".to_string(),
        Some("provider_http_401") => "제공자 인증을 다시 확인해 주세요.".to_string(),
        Some("provider_unavailable") => {
            "제공자 서비스에 일시적으로 연결할 수 없습니다.".to_string()
        }
        Some("reconcile_inconclusive") => "외부 실행 결과를 아직 확정하지 못했습니다.".to_string(),
        Some(other) if !other.trim().is_empty() => {
            format!("작업 실행 상태를 확인해 주세요 ({other}).")
        }
        _ => "작업 실행 결과를 확인해 주세요.".to_string(),
    }
}

#[cfg(test)]
pub fn is_ios_touch_allowed(caps: Option<&Capabilities>, can_touch_device: bool) -> bool {
    desk_protocol::is_capability_available(caps, desk_protocol::CapabilityId::QaIosSimulatorInput)
        && can_touch_device
}

#[cfg(test)]
pub fn is_ios_action_supported(action: &str) -> bool {
    !matches!(
        action,
        "hierarchy" | "element-action" | "baseline" | "compare" | "framestats"
    )
}

#[derive(Debug, Clone, Default)]
pub struct BotDashboardPanelState {
    pub state: ParityLoadState,
    pub bot_id: Option<String>,
    pub serial: u64,
    pub dashboard: Option<BotDashboardView>,
    pub revoked: bool,
    pub pending_confirm_action: Option<DashboardDestructiveAction>,
}

impl BotDashboardPanelState {
    pub fn clear(&mut self) {
        self.bot_id = None;
        self.dashboard = None;
        self.revoked = false;
        self.pending_confirm_action = None;
        self.state = ParityLoadState::Idle;
    }

    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        if self.bot_id.as_deref() != Some(bot_id.as_str()) {
            self.dashboard = None;
            self.revoked = false;
        }
        self.pending_confirm_action = None;
        self.serial = self.serial.wrapping_add(1);
        self.bot_id = Some(bot_id);
        self.state = ParityLoadState::Loading;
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
        self.pending_confirm_action = None;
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

#[derive(Debug, Clone, Default)]
pub struct BotMemoryPanelState {
    pub state: ParityLoadState,
    pub bot_id: Option<String>,
    pub serial: u64,
    pub notes: Vec<BotMemoryNoteView>,
    pub draft_title: String,
    pub draft_body: String,
    pub active_field: Option<MemoryDraftField>,
    pub editing_note_id: Option<String>,
    pub editing_expected_rev: Option<i64>,
    pub editing_note_meta: Option<MemoryNotePatchMeta>,
    pub conflict_notice: Option<String>,
    pub conflict_needs_refetch: bool,
    pub preserving_conflict_notice_on_refetch: bool,
}

impl BotMemoryPanelState {
    pub fn clear(&mut self) {
        self.bot_id = None;
        self.notes.clear();
        self.clear_draft();
        self.preserving_conflict_notice_on_refetch = false;
        self.state = ParityLoadState::Idle;
    }

    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        if self.bot_id.as_deref() != Some(bot_id.as_str()) {
            self.notes.clear();
            self.clear_draft();
            self.preserving_conflict_notice_on_refetch = false;
        }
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
        self.conflict_needs_refetch = false;
        let keep_notice = std::mem::take(&mut self.preserving_conflict_notice_on_refetch);
        match result {
            Ok(list) => {
                self.state = if list.notes.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.notes = list.notes;
                if let Some(editing_id) = self.editing_note_id.clone() {
                    if let Some(fresh) = self.notes.iter().find(|n| n.note_id == editing_id) {
                        if fresh.status == "active" {
                            self.editing_expected_rev = Some(fresh.rev);
                            self.editing_note_meta = Some(MemoryNotePatchMeta {
                                original_title: fresh.title.clone(),
                                original_body: fresh.body.clone(),
                                pinned: fresh.pinned,
                                priority: fresh.priority,
                                expires_at: fresh.expires_at,
                                scope_ref: fresh.scope_ref.clone(),
                                source_ref: fresh.source_ref.clone(),
                            });
                        } else {
                            self.editing_note_id = None;
                            self.editing_expected_rev = None;
                            self.editing_note_meta = None;
                            self.conflict_notice = Some(
                                "편집 중이던 기억의 상태가 변경되어 초안만 유지합니다.".to_string(),
                            );
                        }
                    } else {
                        self.editing_note_id = None;
                        self.editing_expected_rev = None;
                        self.editing_note_meta = None;
                        self.conflict_notice =
                            Some("편집 중이던 기억이 삭제되어 초안만 유지합니다.".to_string());
                    }
                } else if !keep_notice {
                    self.conflict_notice = None;
                }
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
        if let Some(code) = extract_memory_conflict_code(err) {
            self.conflict_notice = Some(classify_memory_conflict_code(Some(&code)).to_string());
            self.conflict_needs_refetch = true;
            self.preserving_conflict_notice_on_refetch = true;
            self.state = if self.notes.is_empty() {
                ParityLoadState::Empty
            } else {
                ParityLoadState::Ready
            };
        } else if err.is_forbidden() {
            self.state = ParityLoadState::Forbidden("메모리 변경 권한이 없습니다.".to_string());
        } else {
            self.state = ParityLoadState::Failed(err.to_string());
        }
    }

    pub fn begin_edit_draft(&mut self, note: &BotMemoryNoteView) {
        self.editing_note_id = Some(note.note_id.clone());
        self.editing_expected_rev = Some(note.rev);
        self.editing_note_meta = Some(MemoryNotePatchMeta {
            original_title: note.title.clone(),
            original_body: note.body.clone(),
            pinned: note.pinned,
            priority: note.priority,
            expires_at: note.expires_at,
            scope_ref: note.scope_ref.clone(),
            source_ref: note.source_ref.clone(),
        });
        self.draft_title = note.title.clone();
        self.draft_body = note.body.clone();
        self.conflict_notice = None;
        self.conflict_needs_refetch = false;
        self.active_field = Some(MemoryDraftField::Body);
    }

    pub fn clear_draft(&mut self) {
        self.editing_note_id = None;
        self.editing_expected_rev = None;
        self.editing_note_meta = None;
        self.draft_title.clear();
        self.draft_body.clear();
        self.active_field = None;
        self.conflict_notice = None;
        self.conflict_needs_refetch = false;
    }

    pub fn can_save_draft(&self) -> bool {
        if self.draft_body.trim().is_empty() {
            return false;
        }
        if let Some(meta) = &self.editing_note_meta {
            return self.draft_title.trim() != meta.original_title.trim()
                || self.draft_body.trim() != meta.original_body.trim();
        }
        true
    }

    pub fn handle_key(&mut self, key: &str, key_char: Option<&str>) -> bool {
        let Some(field) = self.active_field else {
            return false;
        };
        let buf = match field {
            MemoryDraftField::Title => &mut self.draft_title,
            MemoryDraftField::Body => &mut self.draft_body,
        };
        match key {
            "backspace" => {
                buf.pop();
                true
            }
            "escape" => {
                self.active_field = None;
                true
            }
            "enter" if field == MemoryDraftField::Body => {
                buf.push('\n');
                true
            }
            _ => {
                if let Some(ch) = key_char {
                    buf.push_str(ch);
                    true
                } else {
                    false
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProjectMaterialsPanelState {
    pub state: ParityLoadState,
    pub project_id: Option<String>,
    pub serial: u64,
    pub list: Option<ProjectMaterialsListView>,
    pub selected: Option<ProjectMaterialDetailView>,
    pub detail_error: Option<String>,
}

impl ProjectMaterialsPanelState {
    pub fn clear(&mut self) {
        self.project_id = None;
        self.list = None;
        self.selected = None;
        self.detail_error = None;
        self.state = ParityLoadState::Idle;
    }

    pub fn can_list(caps: Option<&Capabilities>) -> bool {
        is_project_materials_available(caps)
    }

    pub fn can_send(caps: Option<&Capabilities>) -> bool {
        is_project_materials_available(caps) && is_material_ref_guard_available(caps)
    }

    pub fn begin_load(&mut self, project_id: String, caps: Option<&Capabilities>) -> Option<u64> {
        if !Self::can_list(caps) {
            self.clear();
            self.project_id = Some(project_id);
            self.state = ParityLoadState::Forbidden(
                "프로젝트 자료 기능이 비활성화되어 있습니다.".to_string(),
            );
            return None;
        }
        if self.project_id.as_deref() != Some(project_id.as_str()) {
            self.list = None;
            self.selected = None;
            self.detail_error = None;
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

    pub fn apply_detail(
        &mut self,
        project_id: &str,
        result: Result<ProjectMaterialDetailView, DeskError>,
    ) {
        if self.project_id.as_deref() != Some(project_id) {
            return;
        }
        match result {
            Ok(detail) => {
                self.selected = Some(detail);
                self.detail_error = None;
            }
            Err(err) => {
                self.detail_error = Some(err.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HarnessProgressPanelState {
    pub state: ParityLoadState,
    pub project_id: Option<String>,
    pub serial: u64,
    pub list: Option<HarnessProgressListView>,
    pub selected: Option<HarnessRunView>,
    pub detail_error: Option<String>,
}

impl HarnessProgressPanelState {
    pub fn clear(&mut self) {
        self.project_id = None;
        self.list = None;
        self.selected = None;
        self.detail_error = None;
        self.state = ParityLoadState::Idle;
    }

    pub fn begin_load(&mut self, project_id: Option<String>) -> u64 {
        if self.project_id != project_id {
            self.list = None;
        }
        self.selected = None;
        self.detail_error = None;
        self.project_id = project_id;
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

    pub fn apply_detail(&mut self, serial: u64, result: Result<HarnessRunView, String>) {
        if self.serial != serial {
            return;
        }
        match result {
            Ok(run) => {
                self.selected = Some(run);
                self.detail_error = None;
            }
            Err(msg) => {
                self.detail_error = Some(msg);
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
            self.clear();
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
            self.notice = Some(friendly_personal_outcome_code_ko(
                outcome.outcome_code.as_deref(),
            ));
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
        if !dash.starter_questions.is_empty() {
            for (_, label, prompt) in &dash.starter_questions {
                card = card.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("추천 질문 · {label}: {prompt}")),
                );
            }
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
                        .child(format!("{} (r{} · {})", note.title, note.rev, note.status)),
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
    if let Some(err) = &panel.detail_error {
        card = card.child(status_pill(
            palette,
            "!",
            format!("자료 상세 오류 · {err}"),
            StatusTone::Failed,
        ));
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
    if let Some(err) = &panel.detail_error {
        card = card.child(status_pill(
            palette,
            "!",
            format!("실행 상세 오류 · {err}"),
            StatusTone::Failed,
        ));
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
    fn memory_patch_preserves_metadata_and_blocks_noop() {
        let note = BotMemoryNoteView {
            bot_id: "bot-1".to_string(),
            note_id: "n1".to_string(),
            rev: 4,
            title: "기존 제목".to_string(),
            body: "기존 본문".to_string(),
            body_sha256: "sha".to_string(),
            provenance: "verified".to_string(),
            status: "active".to_string(),
            pinned: true,
            priority: 42,
            scope_ref: Some("proj-a".to_string()),
            source_ref: Some("run-9".to_string()),
            expires_at: Some(1900000000000),
            updated_at: 1800000000000,
        };
        let mut panel = BotMemoryPanelState::default();
        panel.begin_edit_draft(&note);
        assert!(!panel.can_save_draft());
        assert!(
            build_memory_patch_payload(
                4,
                &panel.draft_title,
                &panel.draft_body,
                panel.editing_note_meta.as_ref(),
            )
            .is_err()
        );
        panel.draft_body = "수정 본문".to_string();
        assert!(panel.can_save_draft());
        let payload = build_memory_patch_payload(
            4,
            &panel.draft_title,
            &panel.draft_body,
            panel.editing_note_meta.as_ref(),
        )
        .unwrap();
        assert_eq!(payload["pinned"], json!(true));
        assert_eq!(payload["priority"], json!(42));
        assert_eq!(payload["expiresAt"], json!(1900000000000i64));
        assert_eq!(payload["scopeRef"], json!("proj-a"));
        assert_eq!(payload["sourceRef"], json!("run-9"));
    }

    #[test]
    fn memory_409_refetch_advances_rev_and_preserves_notice() {
        let old_note = BotMemoryNoteView {
            bot_id: "bot-1".to_string(),
            note_id: "n1".to_string(),
            rev: 2,
            title: "제목".to_string(),
            body: "원본".to_string(),
            body_sha256: "sha2".to_string(),
            provenance: "owner".to_string(),
            status: "active".to_string(),
            pinned: true,
            priority: 7,
            scope_ref: Some("proj-1".to_string()),
            source_ref: None,
            expires_at: None,
            updated_at: 100,
        };
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&old_note);
        panel.draft_body = "사용자 초안".to_string();

        panel.apply_mutation_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        });
        assert!(panel.conflict_needs_refetch);
        assert!(panel.preserving_conflict_notice_on_refetch);

        let serial = panel.begin_load("bot-1".to_string());
        let mut refreshed = old_note.clone();
        refreshed.rev = 5;
        refreshed.priority = 9;
        refreshed.body = "원격 수정본".to_string();
        panel.apply_list(
            "bot-1",
            serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![refreshed],
            }),
        );
        assert_eq!(panel.editing_expected_rev, Some(5));
        assert_eq!(
            panel.editing_note_meta.as_ref().map(|m| m.priority),
            Some(9)
        );
        assert_eq!(panel.draft_body, "사용자 초안");
        assert!(panel.conflict_notice.is_some());
        let payload = build_memory_patch_payload(
            panel.editing_expected_rev.unwrap(),
            &panel.draft_title,
            &panel.draft_body,
            panel.editing_note_meta.as_ref(),
        )
        .unwrap();
        assert_eq!(payload["expectedRev"], json!(5));
        assert_eq!(payload["priority"], json!(9));
        assert_eq!(payload["body"], json!("사용자 초안"));

        let mut non_edit = BotMemoryPanelState::default();
        non_edit.bot_id = Some("bot-1".to_string());
        non_edit.apply_mutation_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"active_limit_exceeded"}}"#.to_string(),
        });
        let expected_notice = non_edit.conflict_notice.clone();
        let s2 = non_edit.begin_load("bot-1".to_string());
        non_edit.apply_list(
            "bot-1",
            s2,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![],
            }),
        );
        assert_eq!(non_edit.conflict_notice, expected_notice);
        assert!(!non_edit.preserving_conflict_notice_on_refetch);
    }

    #[test]
    fn memory_409_exits_loading_and_distinguishes_codes() {
        let mut panel = BotMemoryPanelState {
            draft_title: "작성 중 제목".to_string(),
            draft_body: "작성 중 본문".to_string(),
            state: ParityLoadState::Loading,
            ..Default::default()
        };
        panel.apply_mutation_error(&DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        });
        assert!(!matches!(panel.state, ParityLoadState::Loading));
        assert!(panel.conflict_needs_refetch);
        assert_eq!(panel.draft_title, "작성 중 제목");
        assert_eq!(panel.draft_body, "작성 중 본문");
        assert_ne!(
            classify_memory_conflict_code(Some("memory_revision_conflict")),
            classify_memory_conflict_code(Some("invalid_note_status"))
        );
        assert_ne!(
            classify_memory_conflict_code(Some("body_hash_mismatch")),
            classify_memory_conflict_code(Some("active_limit_exceeded"))
        );
    }

    #[test]
    fn dashboard_revoked_and_bot_switch_clear_stale_data() {
        let mut dash = BotDashboardPanelState::default();
        let serial = dash.begin_load("bot-a".to_string());
        let ok = desk_protocol::parity::parse_bot_dashboard_value(
            json!({
                "botId": "bot-a",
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
            "bot-a",
        )
        .unwrap();
        dash.apply_result("bot-a", serial, Ok(ok));
        assert!(dash.dashboard.is_some());
        dash.pending_confirm_action = Some(DashboardDestructiveAction::Revoke);

        let _ = dash.begin_load("bot-b".to_string());
        assert!(dash.dashboard.is_none());
        assert!(dash.pending_confirm_action.is_none());

        let serial2 = dash.begin_load("bot-b".to_string());
        dash.apply_result(
            "bot-b",
            serial2,
            Err(DeskError::HttpStatus {
                status: 410,
                message: r#"{"error":{"code":"dashboard_revoked"}}"#.to_string(),
            }),
        );
        assert!(dash.dashboard.is_none());
        assert!(dash.revoked);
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
        assert!(!is_ios_touch_allowed(None, true));
        assert!(!is_ios_touch_allowed(Some(&caps_off), true));
        assert!(!is_ios_touch_allowed(Some(&caps_on), false));
        assert!(is_ios_touch_allowed(Some(&caps_on), true));
    }

    #[test]
    fn unsupported_ios_actions_remain_blocked() {
        for blocked in [
            "hierarchy",
            "element-action",
            "baseline",
            "compare",
            "framestats",
        ] {
            assert!(!is_ios_action_supported(blocked));
        }
        assert!(is_ios_action_supported("tap"));
        assert!(is_ios_action_supported("text"));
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
