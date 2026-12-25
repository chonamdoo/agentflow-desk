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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MemoryEditSync {
    #[default]
    Idle,
    Saving {
        serial: u64,
        note_id: String,
        expected_rev: i64,
    },
    Creating {
        serial: u64,
        note_id: String,
    },
    RefetchingConflict {
        serial: u64,
        note_id: String,
    },
    PendingConflict {
        pending_conflict_rev: i64,
    },
    Unavailable,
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
        Some("note_already_exists") => {
            "이미 같은 식별자의 기억이 저장되어 있습니다. 최신 목록을 확인해 주세요."
        }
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
    pub pending_confirm_request: Option<(String, String)>,
}

impl BotDashboardPanelState {
    pub fn clear(&mut self) {
        self.bot_id = None;
        self.dashboard = None;
        self.revoked = false;
        self.pending_confirm_action = None;
        self.pending_confirm_request = None;
        self.state = ParityLoadState::Idle;
    }

    pub fn ensure_confirm_request_id(&mut self, preview_sha256: &str) -> String {
        if let Some((sha, req_id)) = &self.pending_confirm_request
            && sha == preview_sha256
        {
            return req_id.clone();
        }
        let req_id =
            crate::settings_pane::settings_reply_style::settings_personal_draft::new_request_id()
                .unwrap_or_else(|| {
                    let short: String = preview_sha256.chars().take(12).collect();
                    format!("dash-{}-{short}", self.serial)
                });
        self.pending_confirm_request = Some((preview_sha256.to_string(), req_id.clone()));
        req_id
    }

    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        if self.bot_id.as_deref() != Some(bot_id.as_str()) {
            self.dashboard = None;
            self.revoked = false;
            self.pending_confirm_request = None;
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
                if self
                    .pending_confirm_request
                    .as_ref()
                    .is_some_and(|(sha, _)| view.preview_sha256.as_deref() != Some(sha.as_str()))
                {
                    self.pending_confirm_request = None;
                }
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
                self.pending_confirm_request = None;
                self.revoked = true;
                self.state = ParityLoadState::Forbidden(
                    "대시보드가 철회되어 내용을 제거했습니다.".to_string(),
                );
            }
            Err(err) if err.is_forbidden() => {
                self.dashboard = None;
                self.pending_confirm_request = None;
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
    pub pending_create_note_id: Option<String>,
    pub conflict_notice: Option<String>,
    pub non_edit_notice_pending: bool,
    pub pending_realtime_refresh: bool,
    pub edit_sync: MemoryEditSync,
}

impl BotMemoryPanelState {
    pub fn clear(&mut self) {
        self.bot_id = None;
        self.notes.clear();
        self.clear_draft();
        self.non_edit_notice_pending = false;
        self.pending_realtime_refresh = false;
        self.state = ParityLoadState::Idle;
    }

    pub fn begin_load(&mut self, bot_id: String) -> u64 {
        if self.bot_id.as_deref() != Some(bot_id.as_str()) {
            self.notes.clear();
            self.clear_draft();
            self.non_edit_notice_pending = false;
            self.pending_realtime_refresh = false;
        }
        self.serial = self.serial.wrapping_add(1);
        self.bot_id = Some(bot_id);
        self.state = ParityLoadState::Loading;
        self.serial
    }

    pub fn begin_realtime_reload(&mut self, bot_id: &str) -> Option<u64> {
        if self.bot_id.as_deref() != Some(bot_id) {
            return None;
        }
        if matches!(
            self.edit_sync,
            MemoryEditSync::Saving { .. } | MemoryEditSync::RefetchingConflict { .. }
        ) || matches!(self.state, ParityLoadState::Loading)
        {
            self.pending_realtime_refresh = true;
            return None;
        }
        self.pending_realtime_refresh = false;
        self.serial = self.serial.wrapping_add(1);
        Some(self.serial)
    }

    pub fn take_pending_realtime_refresh(
        &mut self,
        bot_id: &str,
        completed_serial: u64,
    ) -> Option<u64> {
        if self.bot_id.as_deref() != Some(bot_id) || self.serial != completed_serial {
            return None;
        }
        if matches!(
            self.edit_sync,
            MemoryEditSync::Saving { .. } | MemoryEditSync::RefetchingConflict { .. }
        ) || matches!(self.state, ParityLoadState::Loading)
        {
            return None;
        }
        if !std::mem::take(&mut self.pending_realtime_refresh) {
            return None;
        }
        self.serial = self.serial.wrapping_add(1);
        Some(self.serial)
    }

    pub fn begin_conflict_refetch(&mut self, bot_id: String, note_id: String) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.bot_id = Some(bot_id);
        self.edit_sync = MemoryEditSync::RefetchingConflict {
            serial: self.serial,
            note_id,
        };
        self.state = ParityLoadState::Loading;
        self.serial
    }

    pub fn apply_list_with_receipt(
        &mut self,
        bot_id: &str,
        serial: u64,
        result: Result<BotMemoryListView, DeskError>,
        patch_receipt: Option<BotMemoryNoteView>,
    ) {
        if self.bot_id.as_deref() != Some(bot_id) || self.serial != serial {
            return;
        }
        let matching_save = match &self.edit_sync {
            MemoryEditSync::Saving {
                serial: save_serial,
                note_id,
                ..
            } if *save_serial == serial && self.editing_note_id.as_deref() == Some(note_id) => {
                Some(note_id.clone())
            }
            _ => None,
        };
        let matching_create = matches!(
            &self.edit_sync,
            MemoryEditSync::Creating {
                serial: create_serial,
                ..
            } if *create_serial == serial
        );
        let matching_conflict_refetch = match &self.edit_sync {
            MemoryEditSync::RefetchingConflict {
                serial: refetch_serial,
                note_id,
            } if *refetch_serial == serial && self.editing_note_id.as_deref() == Some(note_id) => {
                Some(note_id.clone())
            }
            _ => None,
        };
        let keep_non_edit_notice = std::mem::take(&mut self.non_edit_notice_pending);

        if matching_create {
            self.edit_sync = MemoryEditSync::Idle;
            if result.is_ok() {
                self.pending_create_note_id = None;
                self.draft_title.clear();
                self.draft_body.clear();
                self.active_field = None;
                self.conflict_notice = None;
            }
        }

        if let Some(ref saved_id) = matching_save {
            if let Some(receipt) = patch_receipt
                && receipt.bot_id == bot_id
                && receipt.note_id == *saved_id
            {
                self.editing_expected_rev = Some(receipt.rev);
                self.editing_note_meta = Some(MemoryNotePatchMeta {
                    original_title: receipt.title,
                    original_body: receipt.body,
                    pinned: receipt.pinned,
                    priority: receipt.priority,
                    expires_at: receipt.expires_at,
                    scope_ref: receipt.scope_ref,
                    source_ref: receipt.source_ref,
                });
                self.edit_sync = MemoryEditSync::Idle;
                self.conflict_notice = None;
            } else {
                self.edit_sync = MemoryEditSync::Idle;
                self.conflict_notice = Some(
                    "저장 응답을 확인하지 못했습니다. 목록을 새로고침해 확인하세요.".to_string(),
                );
            }
        }

        match result {
            Ok(list) => {
                self.state = if list.notes.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.notes = list.notes;

                if let Some(conflict_note_id) = matching_conflict_refetch {
                    match self.notes.iter().find(|n| n.note_id == conflict_note_id) {
                        Some(fresh) if fresh.status == "active" => {
                            let orig_rev = self.editing_expected_rev.unwrap_or(0);
                            if fresh.rev > orig_rev {
                                self.edit_sync = MemoryEditSync::PendingConflict {
                                    pending_conflict_rev: fresh.rev,
                                };
                                self.conflict_notice = Some(format!(
                                    "다른 곳에서 기억이 변경되었습니다. 최신 내용(r{})을 확인한 뒤 초안을 저장하세요.",
                                    fresh.rev
                                ));
                            } else {
                                self.edit_sync = MemoryEditSync::Idle;
                                self.conflict_notice = Some(
                                    classify_memory_conflict_code(Some("memory_revision_conflict"))
                                        .to_string(),
                                );
                            }
                        }
                        _ => {
                            self.edit_sync = MemoryEditSync::Unavailable;
                            if self.conflict_notice.is_none() {
                                self.conflict_notice = Some(
                                    "편집하던 기억이 삭제되었거나 비활성 상태입니다. 초안은 유지되며 저장할 수 없습니다."
                                        .to_string(),
                                );
                            }
                        }
                    }
                    return;
                }

                if matching_save.is_some() {
                    return;
                }

                if let Some(editing_id) = self.editing_note_id.clone() {
                    match self.notes.iter().find(|n| n.note_id == editing_id) {
                        Some(fresh) if fresh.status == "active" => {
                            let orig_rev = self.editing_expected_rev.unwrap_or(0);
                            if let MemoryEditSync::PendingConflict {
                                pending_conflict_rev,
                            } = self.edit_sync
                                && fresh.rev != pending_conflict_rev
                            {
                                self.edit_sync = MemoryEditSync::Idle;
                                self.conflict_notice = Some(
                                    "다른 곳에서 기억이 다시 변경되었습니다. 저장하면 버전 충돌을 확인합니다."
                                        .to_string(),
                                );
                            } else if fresh.rev > orig_rev
                                && !matches!(self.edit_sync, MemoryEditSync::PendingConflict { .. })
                                && !keep_non_edit_notice
                            {
                                self.conflict_notice = Some(
                                    "다른 곳에서 기억이 변경되었습니다. 저장하면 버전 충돌을 확인합니다."
                                        .to_string(),
                                );
                            }
                        }
                        _ => {
                            self.edit_sync = MemoryEditSync::Unavailable;
                            if !keep_non_edit_notice {
                                self.conflict_notice = Some(
                                    "편집하던 기억이 삭제되었거나 비활성 상태입니다. 초안은 유지되며 저장할 수 없습니다."
                                        .to_string(),
                                );
                            }
                        }
                    }
                } else if !keep_non_edit_notice {
                    self.conflict_notice = None;
                }
            }
            Err(err) if err.is_forbidden() => {
                if matching_conflict_refetch.is_some() {
                    self.edit_sync = MemoryEditSync::Idle;
                }
                self.state = ParityLoadState::Forbidden("메모리 접근 권한이 없습니다.".to_string());
            }
            Err(err) => {
                if matching_conflict_refetch.is_some() {
                    self.edit_sync = MemoryEditSync::Idle;
                }
                self.state = ParityLoadState::Failed(err.to_string());
            }
        }
    }

    pub fn apply_mutation_error_scoped(
        &mut self,
        bot_id: &str,
        serial: u64,
        edit_note_id: Option<&str>,
        err: &DeskError,
    ) -> Option<u64> {
        if self.bot_id.as_deref() != Some(bot_id) {
            return None;
        }
        let code = extract_memory_conflict_code(err);
        if let Some(note_id) = edit_note_id {
            let matches_active_save = matches!(
                &self.edit_sync,
                MemoryEditSync::Saving {
                    serial: save_serial,
                    note_id: active_note_id,
                    ..
                } if *save_serial == serial && active_note_id == note_id
            ) && self.editing_note_id.as_deref() == Some(note_id);
            if !matches_active_save {
                return None;
            }
            if code.as_deref() == Some("memory_revision_conflict") {
                self.conflict_notice =
                    Some(classify_memory_conflict_code(code.as_deref()).to_string());
                return Some(self.begin_conflict_refetch(bot_id.to_string(), note_id.to_string()));
            }
            self.edit_sync = MemoryEditSync::Idle;
            if let Some(ref c) = code {
                self.conflict_notice = Some(classify_memory_conflict_code(Some(c)).to_string());
                self.state = if self.notes.is_empty() {
                    ParityLoadState::Empty
                } else {
                    ParityLoadState::Ready
                };
                self.non_edit_notice_pending = true;
                return Some(self.begin_load(bot_id.to_string()));
            }
            self.state = if err.is_forbidden() {
                ParityLoadState::Forbidden("메모리 변경 권한이 없습니다.".to_string())
            } else {
                ParityLoadState::Failed(err.to_string())
            };
            return None;
        }

        if matches!(
            &self.edit_sync,
            MemoryEditSync::Creating {
                serial: create_serial,
                ..
            } if *create_serial == serial
        ) {
            self.edit_sync = MemoryEditSync::Idle;
        }
        if matches!(
            code.as_deref(),
            Some("note_already_exists" | "note_forgotten")
        ) {
            self.pending_create_note_id = None;
        }

        if let Some(ref c) = code {
            self.conflict_notice = Some(classify_memory_conflict_code(Some(c)).to_string());
            self.non_edit_notice_pending = true;
            self.state = if self.notes.is_empty() {
                ParityLoadState::Empty
            } else {
                ParityLoadState::Ready
            };
            return Some(self.begin_load(bot_id.to_string()));
        }
        self.state = if err.is_forbidden() {
            ParityLoadState::Forbidden("메모리 변경 권한이 없습니다.".to_string())
        } else {
            ParityLoadState::Failed(err.to_string())
        };
        None
    }

    pub fn pending_conflict_note(&self) -> Option<&BotMemoryNoteView> {
        let MemoryEditSync::PendingConflict {
            pending_conflict_rev,
        } = self.edit_sync
        else {
            return None;
        };
        let editing_id = self.editing_note_id.as_deref()?;
        let orig_rev = self.editing_expected_rev?;
        if pending_conflict_rev <= orig_rev {
            return None;
        }
        self.notes.iter().find(|n| {
            n.note_id == editing_id && n.status == "active" && n.rev == pending_conflict_rev
        })
    }

    pub fn confirm_conflict_revision(&mut self, bot_id: &str, expected_pending_rev: i64) -> bool {
        if self.bot_id.as_deref() != Some(bot_id) {
            return false;
        }
        let Some(fresh) = self.pending_conflict_note().cloned() else {
            return false;
        };
        if fresh.rev != expected_pending_rev {
            return false;
        }
        self.editing_expected_rev = Some(fresh.rev);
        self.editing_note_meta = Some(MemoryNotePatchMeta {
            original_title: fresh.title,
            original_body: fresh.body,
            pinned: fresh.pinned,
            priority: fresh.priority,
            expires_at: fresh.expires_at,
            scope_ref: fresh.scope_ref,
            source_ref: fresh.source_ref,
        });
        self.edit_sync = MemoryEditSync::Idle;
        self.conflict_notice = None;
        true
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
        self.pending_create_note_id = None;
        self.draft_title = note.title.clone();
        self.draft_body = note.body.clone();
        self.conflict_notice = None;
        self.non_edit_notice_pending = false;
        self.edit_sync = MemoryEditSync::Idle;
        self.active_field = Some(MemoryDraftField::Body);
    }

    pub fn clear_draft(&mut self) {
        self.editing_note_id = None;
        self.editing_expected_rev = None;
        self.editing_note_meta = None;
        self.pending_create_note_id = None;
        self.draft_title.clear();
        self.draft_body.clear();
        self.active_field = None;
        self.conflict_notice = None;
        self.non_edit_notice_pending = false;
        self.edit_sync = MemoryEditSync::Idle;
    }

    pub fn can_save_draft(&self) -> bool {
        if matches!(self.state, ParityLoadState::Loading) {
            return false;
        }
        if self.draft_body.trim().is_empty() {
            return false;
        }
        if !matches!(self.edit_sync, MemoryEditSync::Idle) {
            return false;
        }
        match (
            &self.editing_note_id,
            self.editing_expected_rev,
            &self.editing_note_meta,
        ) {
            (Some(_), Some(_), Some(meta)) => {
                self.draft_title.trim() != meta.original_title.trim()
                    || self.draft_body.trim() != meta.original_body.trim()
            }
            (None, None, None) => true,
            _ => false,
        }
    }

    pub fn prepare_save_draft(
        &mut self,
        bot_id: &str,
    ) -> Result<(Option<String>, Value, u64), &'static str> {
        if matches!(self.state, ParityLoadState::Loading) {
            return Err("목록을 불러오거나 저장하는 중입니다. 잠시 뒤 다시 시도해 주세요.");
        }
        if !matches!(self.edit_sync, MemoryEditSync::Idle) {
            return Err("현재 상태에서는 기억을 저장할 수 없습니다.");
        }
        if self.draft_body.trim().is_empty() {
            return Err("기억 본문을 입력해 주세요.");
        }
        match (
            self.editing_note_id.clone(),
            self.editing_expected_rev,
            self.editing_note_meta.as_ref(),
        ) {
            (Some(note_id), Some(expected_rev), Some(meta)) => {
                let payload = build_memory_patch_payload(
                    expected_rev,
                    &self.draft_title,
                    &self.draft_body,
                    Some(meta),
                )?;
                let serial = self.begin_load(bot_id.to_string());
                self.edit_sync = MemoryEditSync::Saving {
                    serial,
                    note_id: note_id.clone(),
                    expected_rev,
                };
                Ok((Some(note_id), payload, serial))
            }
            (None, None, None) => {
                let title = if self.draft_title.trim().is_empty() {
                    "새 기억".to_string()
                } else {
                    self.draft_title.clone()
                };
                let note_id = self.pending_create_note_id.clone().unwrap_or_else(|| {
                    crate::settings_pane::settings_reply_style::settings_personal_draft::new_request_id()
                        .unwrap_or_else(|| format!("note-{}", self.serial.wrapping_add(1)))
                });
                self.pending_create_note_id = Some(note_id.clone());
                let payload = json!({
                    "noteId": note_id,
                    "title": title,
                    "body": self.draft_body.clone(),
                    "pinned": false,
                    "priority": 0,
                });
                let serial = self.begin_load(bot_id.to_string());
                self.edit_sync = MemoryEditSync::Creating { serial, note_id };
                Ok((None, payload, serial))
            }
            _ => Err("편집 대상 정보가 불완전해 저장할 수 없습니다."),
        }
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
        if !dash.milestones.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child("목표 단계"),
            );
            for ms in &dash.milestones {
                let tone = match ms.status.as_str() {
                    "completed" => StatusTone::Done,
                    "in_progress" => StatusTone::Running,
                    _ => StatusTone::Idle,
                };
                let label = match ms.status.as_str() {
                    "completed" => "완료",
                    "in_progress" => "진행 중",
                    "planned" => "예정",
                    other => other,
                };
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(type_scale::UI))
                                .text_color(rgb(palette.fg2))
                                .child(ms.title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("근거 {}", ms.verified_evidence_count)),
                                )
                                .child(status_pill(palette, "", label.to_string(), tone)),
                        ),
                );
            }
        }
        if !dash.decision_items.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child("결정 항목"),
            );
            for item in &dash.decision_items {
                let tone = match item.status.as_str() {
                    "resolved" => StatusTone::Done,
                    "dismissed" => StatusTone::Idle,
                    _ => StatusTone::Needs,
                };
                let status_label = match item.status.as_str() {
                    "resolved" => "결정됨",
                    "dismissed" => "제외됨",
                    "open" => "열림",
                    other => other,
                };
                let mut row = div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(type_scale::UI))
                                    .text_color(rgb(palette.fg))
                                    .child(item.title.clone()),
                            )
                            .child(status_pill(palette, "", status_label.to_string(), tone)),
                    );
                if !item.reason.trim().is_empty() {
                    row = row.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(item.reason.clone()),
                    );
                }
                card = card.child(row);
            }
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

    fn sample_note(
        id: &str,
        rev: i64,
        body: &str,
        status: &str,
        priority: i64,
    ) -> BotMemoryNoteView {
        BotMemoryNoteView {
            bot_id: "bot-1".to_string(),
            note_id: id.to_string(),
            rev,
            title: "제목".to_string(),
            body: body.to_string(),
            body_sha256: format!("sha-{rev}"),
            provenance: "owner".to_string(),
            status: status.to_string(),
            pinned: true,
            priority,
            scope_ref: Some("proj-1".to_string()),
            source_ref: Some("run-1".to_string()),
            expires_at: None,
            updated_at: 100,
        }
    }

    #[test]
    fn memory_normal_refetch_preserves_edit_baseline() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "수정 초안".to_string();

        let s = panel.begin_load("bot-1".to_string());
        panel.apply_list_with_receipt(
            "bot-1",
            s,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 5, "원격 수정", "active", 9)],
            }),
            None,
        );
        assert_eq!(panel.editing_expected_rev, Some(4));
        assert_eq!(
            panel.editing_note_meta.as_ref().map(|m| m.priority),
            Some(7)
        );
        assert_eq!(panel.draft_body, "수정 초안");
        assert!(panel.pending_conflict_note().is_none());
        let (_, payload, _) = panel.prepare_save_draft("bot-1").unwrap();
        assert_eq!(payload["expectedRev"], json!(4));
        assert_eq!(payload["priority"], json!(7));
    }

    #[test]
    fn memory_unrelated_409_does_not_authorize_edit_rebase() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "초안".to_string();

        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"invalid_note_status"}}"#.to_string(),
        };
        let refetch_serial = panel
            .apply_mutation_error_scoped("bot-1", 99, None, &err)
            .unwrap();
        let expected_notice = panel.conflict_notice.clone();
        panel.apply_list_with_receipt(
            "bot-1",
            refetch_serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 5, "원격", "active", 9)],
            }),
            None,
        );
        assert_eq!(panel.editing_expected_rev, Some(4));
        assert_eq!(panel.conflict_notice, expected_notice);
        assert!(panel.pending_conflict_note().is_none());
        assert!(!panel.confirm_conflict_revision("bot-1", 5));
    }

    #[test]
    fn memory_edit_409_requires_explicit_revision_confirmation() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "사용자 초안".to_string();

        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        };
        let refetch_serial = panel
            .apply_mutation_error_scoped("bot-1", save_serial, Some("n1"), &err)
            .unwrap();
        panel.apply_list_with_receipt(
            "bot-1",
            refetch_serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 5, "원격 수정본", "active", 9)],
            }),
            None,
        );
        assert_eq!(panel.editing_expected_rev, Some(4));
        assert!(!panel.can_save_draft());
        assert!(panel.prepare_save_draft("bot-1").is_err());
        assert_eq!(panel.pending_conflict_note().map(|n| n.rev), Some(5));
        assert!(panel.confirm_conflict_revision("bot-1", 5));
        assert_eq!(panel.editing_expected_rev, Some(5));
        assert_eq!(
            panel.editing_note_meta.as_ref().map(|m| m.priority),
            Some(9)
        );
        assert_eq!(panel.draft_body, "사용자 초안");
        assert!(panel.can_save_draft());
        let (nid, payload, _) = panel.prepare_save_draft("bot-1").unwrap();
        assert_eq!(nid.as_deref(), Some("n1"));
        assert_eq!(payload["expectedRev"], json!(5));
        assert_eq!(payload["priority"], json!(9));
    }

    #[test]
    fn memory_conflict_confirmation_rejects_changed_revision() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "초안".to_string();
        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        };
        let refetch_serial = panel
            .apply_mutation_error_scoped("bot-1", save_serial, Some("n1"), &err)
            .unwrap();
        panel.apply_list_with_receipt(
            "bot-1",
            refetch_serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 5, "r5", "active", 9)],
            }),
            None,
        );
        let s2 = panel.begin_load("bot-1".to_string());
        panel.apply_list_with_receipt(
            "bot-1",
            s2,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 6, "r6", "active", 10)],
            }),
            None,
        );
        assert!(!panel.confirm_conflict_revision("bot-1", 5));
        assert_eq!(panel.editing_expected_rev, Some(4));
    }

    #[test]
    fn memory_missing_or_inactive_edit_never_becomes_create() {
        for notes in [vec![], vec![sample_note("n1", 5, "비활성", "forgotten", 7)]] {
            let mut panel = BotMemoryPanelState::default();
            panel.bot_id = Some("bot-1".to_string());
            panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
            panel.draft_body = "초안".to_string();
            let s = panel.begin_load("bot-1".to_string());
            panel.apply_list_with_receipt(
                "bot-1",
                s,
                Ok(BotMemoryListView {
                    bot_id: "bot-1".to_string(),
                    notes,
                }),
                None,
            );
            assert_eq!(panel.edit_sync, MemoryEditSync::Unavailable);
            assert_eq!(panel.editing_note_id.as_deref(), Some("n1"));
            assert_eq!(panel.editing_expected_rev, Some(4));
            assert_eq!(panel.draft_body, "초안");
            assert!(!panel.can_save_draft());
            assert!(panel.prepare_save_draft("bot-1").is_err());
        }
    }

    #[test]
    fn memory_patch_success_uses_receipt_revision() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "저장 내용".to_string();
        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();
        let receipt = sample_note("n1", 5, "저장 내용", "active", 7);
        panel.apply_list_with_receipt(
            "bot-1",
            save_serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 6, "다른 작성자", "active", 8)],
            }),
            Some(receipt),
        );
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);
        assert_eq!(panel.editing_expected_rev, Some(5));
        assert!(!panel.can_save_draft());
    }

    #[test]
    fn memory_stale_conflict_response_cannot_change_current_edit() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "초안".to_string();
        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        };
        assert!(
            panel
                .apply_mutation_error_scoped("bot-other", save_serial, Some("n1"), &err)
                .is_none()
        );
        assert!(
            panel
                .apply_mutation_error_scoped("bot-1", save_serial + 1, Some("n1"), &err)
                .is_none()
        );
        assert!(
            panel
                .apply_mutation_error_scoped("bot-1", save_serial, Some("n2"), &err)
                .is_none()
        );
        panel.clear_draft();
        assert!(
            panel
                .apply_mutation_error_scoped("bot-1", save_serial, Some("n1"), &err)
                .is_none()
        );
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);
    }

    #[test]
    fn memory_failed_conflict_refetch_preserves_draft_and_baseline() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "초안".to_string();
        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
        };
        let refetch_serial = panel
            .apply_mutation_error_scoped("bot-1", save_serial, Some("n1"), &err)
            .unwrap();
        panel.apply_list_with_receipt(
            "bot-1",
            refetch_serial,
            Err(DeskError::Transport("offline".to_string())),
            None,
        );
        assert_eq!(panel.editing_expected_rev, Some(4));
        assert_eq!(panel.draft_body, "초안");
        assert!(panel.pending_conflict_note().is_none());
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);
    }

    #[test]
    fn memory_non_edit_409_preserves_notice() {
        let mut non_edit = BotMemoryPanelState::default();
        non_edit.bot_id = Some("bot-1".to_string());
        let err = DeskError::HttpStatus {
            status: 409,
            message: r#"{"error":{"code":"active_limit_exceeded"}}"#.to_string(),
        };
        let s2 = non_edit
            .apply_mutation_error_scoped("bot-1", 1, None, &err)
            .unwrap();
        let expected_notice = non_edit.conflict_notice.clone();
        non_edit.apply_list_with_receipt(
            "bot-1",
            s2,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![],
            }),
            None,
        );
        assert_eq!(non_edit.conflict_notice, expected_notice);
        assert!(!non_edit.non_edit_notice_pending);
    }

    #[test]
    fn memory_409_exits_loading_and_distinguishes_codes() {
        let mut panel = BotMemoryPanelState {
            bot_id: Some("bot-1".to_string()),
            draft_title: "작성 중 제목".to_string(),
            draft_body: "작성 중 본문".to_string(),
            state: ParityLoadState::Loading,
            ..Default::default()
        };
        let _ = panel.apply_mutation_error_scoped(
            "bot-1",
            1,
            None,
            &DeskError::HttpStatus {
                status: 409,
                message: r#"{"error":{"code":"memory_revision_conflict"}}"#.to_string(),
            },
        );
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

    #[test]
    fn memory_create_blocks_double_submit_and_reuses_note_id() {
        let mut panel = BotMemoryPanelState::default();
        panel.bot_id = Some("bot-1".to_string());
        panel.draft_title = "제목".to_string();
        panel.draft_body = "새 기억 본문".to_string();
        assert!(panel.can_save_draft());

        let (note_id_arg, payload, serial1) = panel.prepare_save_draft("bot-1").unwrap();
        assert!(note_id_arg.is_none());
        let first_note_id = payload["noteId"].as_str().unwrap().to_string();
        assert!(!first_note_id.is_empty());
        assert!(!panel.can_save_draft());
        assert!(matches!(panel.edit_sync, MemoryEditSync::Creating { .. }));
        assert!(panel.prepare_save_draft("bot-1").is_err());

        let net_err = DeskError::Transport("offline".to_string());
        assert!(
            panel
                .apply_mutation_error_scoped("bot-1", serial1, None, &net_err)
                .is_none()
        );
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);
        panel.state = ParityLoadState::Ready;
        assert!(panel.can_save_draft());

        let (_, retry_payload, serial2) = panel.prepare_save_draft("bot-1").unwrap();
        assert_eq!(
            retry_payload["noteId"].as_str(),
            Some(first_note_id.as_str())
        );

        panel.apply_list_with_receipt(
            "bot-1",
            serial2,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![],
            }),
            None,
        );
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);
        assert!(panel.pending_create_note_id.is_none());
        assert!(panel.draft_body.is_empty());
    }

    #[test]
    fn dashboard_confirm_reuses_request_id_per_preview_sha() {
        let mut panel = BotDashboardPanelState::default();
        let req1 = panel.ensure_confirm_request_id("sha-a");
        let req2 = panel.ensure_confirm_request_id("sha-a");
        assert_eq!(req1, req2);
        let req3 = panel.ensure_confirm_request_id("sha-b");
        assert_ne!(req1, req3);
    }

    #[test]
    fn memory_realtime_reload_defers_while_saving_and_preserves_receipt_and_draft() {
        let mut panel = BotMemoryPanelState::default();
        let initial = panel.begin_load("bot-1".to_string());
        panel.apply_list_with_receipt(
            "bot-1",
            initial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 4, "원본", "active", 7)],
            }),
            None,
        );

        assert_eq!(panel.begin_realtime_reload("bot-other"), None);
        assert!(!panel.pending_realtime_refresh);

        panel.begin_edit_draft(&sample_note("n1", 4, "원본", "active", 7));
        panel.draft_body = "수정 초안".to_string();
        let (_, _, save_serial) = panel.prepare_save_draft("bot-1").unwrap();

        assert_eq!(panel.begin_realtime_reload("bot-1"), None);
        assert!(panel.pending_realtime_refresh);
        assert_eq!(panel.serial, save_serial);

        assert_eq!(
            panel.take_pending_realtime_refresh("bot-1", save_serial),
            None
        );
        assert!(panel.pending_realtime_refresh);

        panel.apply_list_with_receipt(
            "bot-1",
            save_serial,
            Ok(BotMemoryListView {
                bot_id: "bot-1".to_string(),
                notes: vec![sample_note("n1", 5, "수정 초안", "active", 7)],
            }),
            Some(sample_note("n1", 5, "수정 초안", "active", 7)),
        );
        assert_eq!(panel.editing_expected_rev, Some(5));
        assert_eq!(panel.edit_sync, MemoryEditSync::Idle);

        assert_eq!(
            panel.take_pending_realtime_refresh("bot-1", save_serial.saturating_sub(1)),
            None
        );
        assert!(panel.pending_realtime_refresh);

        let follow_up = panel
            .take_pending_realtime_refresh("bot-1", save_serial)
            .expect("follow-up serial");
        assert!(follow_up > save_serial);
        assert!(!panel.pending_realtime_refresh);
        assert_eq!(panel.draft_body, "수정 초안");
        assert_eq!(panel.notes.len(), 1);

        let direct = panel
            .begin_realtime_reload("bot-1")
            .expect("direct realtime reload");
        assert!(direct > follow_up);
        assert_eq!(panel.state, ParityLoadState::Ready);
        assert_eq!(panel.draft_body, "수정 초안");
    }
}
