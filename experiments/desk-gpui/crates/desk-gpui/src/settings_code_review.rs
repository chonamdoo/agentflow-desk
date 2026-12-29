use crate::ui_components::nara::NaraDisplayLang;
use desk_ui_kit::lang_format;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::{
    AccountAuthState, AfBoardRunReview, AfProjectState, AfReviewApiError, AfReviewModelOption,
    AfReviewMutationResponse, AfReviewStatusResponse, AfReviewUnit, AfState, Capabilities,
    CapabilityId, CapabilityState, DEFAULT_ACCOUNT_ID, Project, ProviderAccountWithStatus,
    RateLimitWindow, ReviewCandidate, ReviewFloor, ReviewPolicy, ReviewSlot,
    UpdateAfReviewFloorRequest, UpdateAfReviewPolicyRequest, is_capability_available,
    normalize_provider_key, resolve_capability_state,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::*, px, rgb, rgba,
};

use crate::banners::capability_reason;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius,
    space, status_pill, type_scale,
};
use crate::ui_components::{
    render_fill_column_wide, render_section_stack, render_sunk_section_card, render_wrap_row,
    render_wrap_row_between, render_wrap_row_tight,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeReviewPolicyDraft {
    pub revision: Option<String>,
    pub parallel: bool,
    pub max_rounds: u8,
    pub slots: Vec<ReviewSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewAccountOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewSubscriptionTier {
    Zero,
    Single,
    Multi,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSubscriptionSummary {
    pub tier: ReviewSubscriptionTier,
    pub label: String,
    pub summary: String,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewLifecycleKind {
    Quota5h,
    QuotaWeekly,
    Cancelled,
    AuthLost,
    FailingOver,
    Held,
    Reauth,
    Resume,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewLifecycleBadge {
    pub kind: ReviewLifecycleKind,
    pub label: String,
    pub detail: Option<String>,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedReviewPolicyError {
    pub code: String,
    pub title: String,
    pub detail: String,
    pub is_conflict: bool,
    pub is_kit_too_old: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewProjectOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct CandidatePatch {
    pub provider: Option<String>,
    pub account_id: Option<String>,
    pub model: Option<Option<String>>,
    pub effort: Option<Option<String>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RefreshDraftMode {
    #[default]
    KeepRevision,
    RebaseRevision,
    ClearDraft,
}

#[derive(Clone)]
pub struct CodeReviewCallbacks {
    pub on_load_status: Arc<dyn Fn(Option<Capabilities>, String, bool, u64) + Send + Sync>,
    pub on_save_policy:
        Arc<dyn Fn(Option<Capabilities>, UpdateAfReviewPolicyRequest, u64) + Send + Sync>,
    pub on_set_floor:
        Arc<dyn Fn(Option<Capabilities>, UpdateAfReviewFloorRequest, u64) + Send + Sync>,
    pub on_open_accounts: Arc<dyn Fn() + Send + Sync>,
}

impl Default for CodeReviewCallbacks {
    fn default() -> Self {
        Self {
            on_load_status: Arc::new(|_, _, _, _| {}),
            on_save_policy: Arc::new(|_, _, _| {}),
            on_set_floor: Arc::new(|_, _, _| {}),
            on_open_accounts: Arc::new(|| {}),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CodeReviewSettingsState {
    pub display_lang: NaraDisplayLang,
    pub selected_project_id: String,
    pub status: Option<AfReviewStatusResponse>,
    pub draft_override_project_id: Option<String>,
    pub draft_override: Option<CodeReviewPolicyDraft>,
    pub in_flight_saved_draft: Option<(String, CodeReviewPolicyDraft)>,
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub rate_windows: Vec<RateLimitWindow>,
    pub loading: bool,
    pub saving: bool,
    pub load_error: Option<String>,
    pub policy_error: Option<FormattedReviewPolicyError>,
    pub save_success_msg: Option<String>,
    pub pending_floor_confirm: Option<ReviewFloor>,
    pub pending_refresh_mode: RefreshDraftMode,
    pub status_seq: u64,
    pub active_status_seq: Option<u64>,
    pub mutation_seq: u64,
    pub active_mutation_seq: Option<u64>,
    pub loaded_project_id: Option<String>,
}

impl CodeReviewSettingsState {
    pub fn resolve_project_options(
        projects: &[Project],
        af_state: Option<&AfState>,
    ) -> Vec<ReviewProjectOption> {
        let active: Vec<&Project> = projects
            .iter()
            .filter(|project| project.archived_at.is_none())
            .collect();
        if let Some(af) = af_state
            && !af.projects.is_empty()
        {
            return af
                .projects
                .iter()
                .map(|af_proj: &AfProjectState| {
                    let name = active
                        .iter()
                        .find(|p| p.id == af_proj.id)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| af_proj.id.clone());
                    ReviewProjectOption {
                        id: af_proj.id.clone(),
                        name,
                    }
                })
                .collect();
        }
        active
            .into_iter()
            .map(|project| ReviewProjectOption {
                id: project.id.clone(),
                name: project.name.clone(),
            })
            .collect()
    }

    pub fn reconcile_selected_project(
        &mut self,
        options: &[ReviewProjectOption],
        preferred: Option<&str>,
    ) -> bool {
        if !self.selected_project_id.is_empty()
            && options.iter().any(|opt| opt.id == self.selected_project_id)
        {
            return false;
        }
        let next = preferred
            .filter(|pid| options.iter().any(|opt| opt.id == *pid))
            .map(ToString::to_string)
            .or_else(|| options.first().map(|opt| opt.id.clone()))
            .unwrap_or_default();
        if next == self.selected_project_id {
            return false;
        }
        self.select_project_local(next);
        true
    }

    pub fn select_project_local(&mut self, project_id: String) {
        if self.selected_project_id == project_id {
            return;
        }
        self.selected_project_id = project_id;
        self.status = None;
        self.draft_override_project_id = None;
        self.draft_override = None;
        self.in_flight_saved_draft = None;
        self.loading = false;
        self.saving = false;
        self.load_error = None;
        self.policy_error = None;
        self.save_success_msg = None;
        self.pending_floor_confirm = None;
        self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
        self.status_seq = self.status_seq.wrapping_add(1);
        self.active_status_seq = None;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        self.active_mutation_seq = None;
        self.loaded_project_id = None;
    }

    pub fn baseline_draft(&self) -> Option<CodeReviewPolicyDraft> {
        let status = self.status.as_ref()?;
        Some(draft_from_review_status(status, &self.accounts))
    }

    pub fn active_draft(&self) -> Option<CodeReviewPolicyDraft> {
        if let (Some(pid), Some(draft)) = (&self.draft_override_project_id, &self.draft_override)
            && pid == &self.selected_project_id
        {
            return Some(draft.clone());
        }
        self.baseline_draft()
    }

    pub fn is_dirty(&self) -> bool {
        match (self.active_draft(), self.baseline_draft()) {
            (Some(active), Some(baseline)) => active != baseline,
            _ => false,
        }
    }

    pub fn can_edit_policy(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|st| st.supports_policy_config)
            && !self.saving
    }

    pub fn account_blockers(&self) -> Vec<String> {
        let lang = self.display_lang;
        match (self.active_draft(), self.status.as_ref()) {
            (Some(draft), Some(status)) => get_draft_account_blockers(&draft, status, lang),
            _ => Vec::new(),
        }
    }

    pub fn can_save(&self) -> bool {
        let Some(status) = self.status.as_ref() else {
            return false;
        };
        if !status.supports_policy_config || self.saving || self.loading {
            return false;
        }
        if !self.account_blockers().is_empty() {
            return false;
        }
        self.is_dirty() || status.stack_conflict
    }

    pub fn begin_refresh(&mut self, mode: RefreshDraftMode) -> Option<(String, bool, u64)> {
        if self.selected_project_id.is_empty() || self.saving {
            return None;
        }
        self.status_seq = self.status_seq.wrapping_add(1);
        let seq = self.status_seq;
        self.active_status_seq = Some(seq);
        self.loading = true;
        self.load_error = None;
        self.save_success_msg = None;
        self.pending_refresh_mode = mode;
        Some((self.selected_project_id.clone(), true, seq))
    }

    pub fn begin_initial_load_if_needed(&mut self) -> Option<(String, bool, u64)> {
        if self.selected_project_id.is_empty() || self.loading || self.saving {
            return None;
        }
        if self.loaded_project_id.as_deref() == Some(self.selected_project_id.as_str())
            && self.status.is_some()
        {
            return None;
        }
        self.status_seq = self.status_seq.wrapping_add(1);
        let seq = self.status_seq;
        self.active_status_seq = Some(seq);
        self.loading = true;
        self.load_error = None;
        self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
        Some((self.selected_project_id.clone(), false, seq))
    }

    pub fn apply_status_result(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewStatusResponse, AfReviewApiError>,
    ) {
        let lang = self.display_lang;
        if project_id != self.selected_project_id {
            return;
        }
        let mode = match request_seq {
            Some(seq) => {
                if self.active_status_seq != Some(seq) || seq != self.status_seq || self.saving {
                    return;
                }
                self.active_status_seq = None;
                self.loading = false;
                std::mem::take(&mut self.pending_refresh_mode)
            }
            None => {
                if self.saving || self.loading || self.status.is_some() {
                    return;
                }
                RefreshDraftMode::KeepRevision
            }
        };
        match result {
            Ok(fresh) => {
                self.loaded_project_id = Some(project_id.to_string());
                self.load_error = None;
                let fresh_rev = fresh
                    .revision
                    .clone()
                    .or_else(|| fresh.policy.as_ref().and_then(|p| p.revision.clone()));
                match mode {
                    RefreshDraftMode::ClearDraft => {
                        if self.draft_override_project_id.as_deref() == Some(project_id) {
                            self.draft_override_project_id = None;
                            self.draft_override = None;
                        }
                        self.policy_error = None;
                    }
                    RefreshDraftMode::RebaseRevision => {
                        if self.draft_override_project_id.as_deref() == Some(project_id)
                            && let Some(draft) = self.draft_override.as_mut()
                        {
                            draft.revision = fresh_rev;
                            self.policy_error = None;
                            self.save_success_msg = Some(
                                lang.text("최신 판을 불러왔으며 입력 중인 초안을 유지했습니다.", "Loaded the latest version and kept the draft you were editing.").to_string(),
                            );
                        } else if self.policy_error.as_ref().is_some_and(|e| e.is_conflict) {
                            self.policy_error = None;
                        }
                    }
                    RefreshDraftMode::KeepRevision => {}
                }
                self.status = Some(fresh);
            }
            Err(err) => {
                if self.status.is_none() {
                    self.load_error = Some(err.message.clone());
                } else {
                    self.policy_error = Some(format_review_refresh_error(&err, lang));
                }
            }
        }
    }

    pub fn mutate_draft<F>(&mut self, updater: F) -> bool
    where
        F: FnOnce(
            &mut CodeReviewPolicyDraft,
            &AfReviewStatusResponse,
            &[ProviderAccountWithStatus],
        ),
    {
        if !self.can_edit_policy() || self.selected_project_id.is_empty() {
            return false;
        }
        let Some(status) = self.status.as_ref() else {
            return false;
        };
        let Some(mut next) = self.active_draft() else {
            return false;
        };
        updater(&mut next, status, &self.accounts);
        self.save_success_msg = None;
        self.draft_override_project_id = Some(self.selected_project_id.clone());
        self.draft_override = Some(next);
        true
    }

    pub fn set_parallel(&mut self, enabled: bool) -> bool {
        if self.status.as_ref().is_none_or(|st| st.usable_count == 0) {
            return false;
        }
        self.mutate_draft(|draft, _, _| {
            draft.parallel = enabled;
        })
    }

    pub fn set_max_rounds(&mut self, rounds: u8) -> bool {
        self.mutate_draft(|draft, status, _| {
            draft.max_rounds =
                rounds.clamp(status.resolved_min_rounds(), status.resolved_max_rounds());
        })
    }

    pub fn add_slot(&mut self) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            *draft = add_reviewer_slot(draft, status, accounts);
        })
    }

    pub fn remove_slot(&mut self, slot_index: usize) -> bool {
        self.mutate_draft(|draft, _, _| {
            *draft = remove_reviewer_slot(draft, slot_index);
        })
    }

    pub fn add_backup(&mut self, slot_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            *draft = add_slot_backup(draft, slot_index, status, accounts);
        })
    }

    #[cfg(feature = "test-support")]
    pub fn update_backup(
        &mut self,
        slot_index: usize,
        backup_index: usize,
        patch: CandidatePatch,
    ) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            *draft = update_slot_backup(draft, slot_index, backup_index, patch, status, accounts);
        })
    }

    pub fn move_backup(&mut self, slot_index: usize, backup_index: usize, move_up: bool) -> bool {
        self.mutate_draft(|draft, _, _| {
            *draft = move_slot_backup(draft, slot_index, backup_index, move_up);
        })
    }

    pub fn remove_backup(&mut self, slot_index: usize, backup_index: usize) -> bool {
        self.mutate_draft(|draft, _, _| {
            *draft = remove_slot_backup(draft, slot_index, backup_index);
        })
    }

    pub fn cycle_slot_primary_provider(&mut self, slot_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(slot) = draft.slots.get(slot_index) else {
                return;
            };
            let providers: Vec<String> = status.units.iter().map(|u| u.provider.clone()).collect();
            if let Some(next_provider) = cycle_required(&slot.primary.provider, &providers) {
                *draft = update_slot_primary(
                    draft,
                    slot_index,
                    CandidatePatch {
                        provider: Some(next_provider),
                        ..Default::default()
                    },
                    status,
                    accounts,
                );
            }
        })
    }

    pub fn cycle_slot_primary_account(&mut self, slot_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(slot) = draft.slots.get(slot_index) else {
                return;
            };
            let unit = find_unit(status, &slot.primary.provider);
            let ids: Vec<String> = get_unit_account_options(unit, accounts)
                .into_iter()
                .map(|opt| opt.id)
                .collect();
            if let Some(next_acc) = cycle_required(&slot.primary.account_id, &ids) {
                *draft = update_slot_primary(
                    draft,
                    slot_index,
                    CandidatePatch {
                        account_id: Some(next_acc),
                        ..Default::default()
                    },
                    status,
                    accounts,
                );
            }
        })
    }

    pub fn cycle_slot_primary_model(&mut self, slot_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(slot) = draft.slots.get(slot_index) else {
                return;
            };
            let ids: Vec<String> = get_models_for_provider(status, &slot.primary.provider)
                .iter()
                .map(|m| m.id.clone())
                .collect();
            if ids.is_empty() && slot.primary.model.is_none() {
                return;
            }
            let next_model = cycle_optional(slot.primary.model.as_deref(), &ids);
            *draft = update_slot_primary(
                draft,
                slot_index,
                CandidatePatch {
                    model: Some(next_model),
                    ..Default::default()
                },
                status,
                accounts,
            );
        })
    }

    pub fn cycle_slot_primary_effort(&mut self, slot_index: usize, allow_effort_max: bool) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(slot) = draft.slots.get(slot_index) else {
                return;
            };
            let efforts = get_efforts_for_model(
                status,
                &slot.primary.provider,
                slot.primary.model.as_deref(),
                allow_effort_max,
            );
            if efforts.is_empty() && slot.primary.effort.is_none() {
                return;
            }
            let next_effort = cycle_optional(slot.primary.effort.as_deref(), &efforts);
            *draft = update_slot_primary(
                draft,
                slot_index,
                CandidatePatch {
                    effort: Some(next_effort),
                    ..Default::default()
                },
                status,
                accounts,
            );
        })
    }

    pub fn cycle_backup_provider(&mut self, slot_index: usize, backup_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(backup) = draft
                .slots
                .get(slot_index)
                .and_then(|s| s.backups.get(backup_index))
            else {
                return;
            };
            let providers: Vec<String> = status.units.iter().map(|u| u.provider.clone()).collect();
            if let Some(next_provider) = cycle_required(&backup.provider, &providers) {
                *draft = update_slot_backup(
                    draft,
                    slot_index,
                    backup_index,
                    CandidatePatch {
                        provider: Some(next_provider),
                        ..Default::default()
                    },
                    status,
                    accounts,
                );
            }
        })
    }

    pub fn cycle_backup_account(&mut self, slot_index: usize, backup_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(backup) = draft
                .slots
                .get(slot_index)
                .and_then(|s| s.backups.get(backup_index))
            else {
                return;
            };
            let unit = find_unit(status, &backup.provider);
            let ids: Vec<String> = get_unit_account_options(unit, accounts)
                .into_iter()
                .map(|opt| opt.id)
                .collect();
            if let Some(next_acc) = cycle_required(&backup.account_id, &ids) {
                *draft = update_slot_backup(
                    draft,
                    slot_index,
                    backup_index,
                    CandidatePatch {
                        account_id: Some(next_acc),
                        ..Default::default()
                    },
                    status,
                    accounts,
                );
            }
        })
    }

    pub fn cycle_backup_model(&mut self, slot_index: usize, backup_index: usize) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(backup) = draft
                .slots
                .get(slot_index)
                .and_then(|s| s.backups.get(backup_index))
            else {
                return;
            };
            let ids: Vec<String> = get_models_for_provider(status, &backup.provider)
                .iter()
                .map(|m| m.id.clone())
                .collect();
            if ids.is_empty() && backup.model.is_none() {
                return;
            }
            let next_model = cycle_optional(backup.model.as_deref(), &ids);
            *draft = update_slot_backup(
                draft,
                slot_index,
                backup_index,
                CandidatePatch {
                    model: Some(next_model),
                    ..Default::default()
                },
                status,
                accounts,
            );
        })
    }

    pub fn cycle_backup_effort(
        &mut self,
        slot_index: usize,
        backup_index: usize,
        allow_effort_max: bool,
    ) -> bool {
        self.mutate_draft(|draft, status, accounts| {
            let Some(backup) = draft
                .slots
                .get(slot_index)
                .and_then(|s| s.backups.get(backup_index))
            else {
                return;
            };
            let efforts = get_efforts_for_model(
                status,
                &backup.provider,
                backup.model.as_deref(),
                allow_effort_max,
            );
            if efforts.is_empty() && backup.effort.is_none() {
                return;
            }
            let next_effort = cycle_optional(backup.effort.as_deref(), &efforts);
            *draft = update_slot_backup(
                draft,
                slot_index,
                backup_index,
                CandidatePatch {
                    effort: Some(next_effort),
                    ..Default::default()
                },
                status,
                accounts,
            );
        })
    }

    pub fn reset_draft(&mut self) {
        self.draft_override_project_id = None;
        self.draft_override = None;
        self.policy_error = None;
        self.save_success_msg = None;
    }

    pub fn request_floor_toggle(&mut self) -> bool {
        let Some(status) = self.status.as_ref() else {
            return false;
        };
        if !status.supports_review_config || self.saving || self.loading {
            return false;
        }
        let target = if status.floor == ReviewFloor::Single.as_str() {
            ReviewFloor::CrossProvider
        } else {
            ReviewFloor::Single
        };
        self.pending_floor_confirm = Some(target);
        true
    }

    pub fn cancel_floor_confirm(&mut self) {
        self.pending_floor_confirm = None;
    }

    pub fn begin_confirm_floor(&mut self) -> Option<(UpdateAfReviewFloorRequest, u64)> {
        let status = self.status.as_ref()?;
        if !status.supports_review_config
            || self.saving
            || self.loading
            || self.selected_project_id.is_empty()
        {
            return None;
        }
        let target = self.pending_floor_confirm.take()?;
        self.status_seq = self.status_seq.wrapping_add(1);
        self.active_status_seq = None;
        self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        let seq = self.mutation_seq;
        self.active_mutation_seq = Some(seq);
        self.saving = true;
        self.policy_error = None;
        self.save_success_msg = None;
        Some((
            UpdateAfReviewFloorRequest {
                project_id: self.selected_project_id.clone(),
                floor: target.as_str().to_string(),
                confirm: true,
            },
            seq,
        ))
    }

    pub fn begin_save_policy(&mut self) -> Option<(UpdateAfReviewPolicyRequest, u64)> {
        if !self.can_save() || self.selected_project_id.is_empty() {
            return None;
        }
        let draft = self.active_draft()?;
        let req = build_update_policy_payload(&self.selected_project_id, &draft);
        self.status_seq = self.status_seq.wrapping_add(1);
        self.active_status_seq = None;
        self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
        self.mutation_seq = self.mutation_seq.wrapping_add(1);
        let seq = self.mutation_seq;
        self.active_mutation_seq = Some(seq);
        self.in_flight_saved_draft = Some((self.selected_project_id.clone(), draft));
        self.saving = true;
        self.policy_error = None;
        self.save_success_msg = None;
        Some((req, seq))
    }

    pub fn apply_policy_saved(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewMutationResponse, AfReviewApiError>,
    ) {
        let lang = self.display_lang;
        if project_id != self.selected_project_id {
            return;
        }
        if let Some(seq) = request_seq
            && (self.active_mutation_seq != Some(seq) || seq != self.mutation_seq)
        {
            return;
        }
        self.active_mutation_seq = None;
        self.saving = false;
        let saved_snapshot = self.in_flight_saved_draft.take();
        match result {
            Ok(res) if !res.ok => {
                self.policy_error = Some(FormattedReviewPolicyError {
                    code: "mutation_refused".to_string(),
                    title: lang
                        .text(
                            "리뷰 정책을 저장하지 못했습니다",
                            "Couldn't save the review policy",
                        )
                        .to_string(),
                    detail: lang
                        .text(
                            "서버가 변경 완료(ok=true)를 확인하지 않았습니다.",
                            "The server didn't confirm the change (ok=true).",
                        )
                        .to_string(),
                    is_conflict: false,
                    is_kit_too_old: false,
                });
            }
            Ok(res) => {
                self.status_seq = self.status_seq.wrapping_add(1);
                self.active_status_seq = None;
                self.loading = false;
                self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
                self.status = Some(res.status);
                self.loaded_project_id = Some(project_id.to_string());
                if let (Some((saved_pid, saved_draft)), Some(cur_pid), Some(cur_draft)) = (
                    saved_snapshot,
                    self.draft_override_project_id.as_deref(),
                    self.draft_override.as_ref(),
                ) && saved_pid == project_id
                    && cur_pid == project_id
                    && cur_draft == &saved_draft
                {
                    self.draft_override_project_id = None;
                    self.draft_override = None;
                }
                self.policy_error = None;
                self.save_success_msg = Some(
                    lang.text("리뷰 정책을 저장했습니다.", "Saved the review policy.")
                        .to_string(),
                );
            }
            Err(err) => {
                self.policy_error = Some(format_review_policy_error(&err, lang));
            }
        }
    }

    pub fn apply_floor_saved(
        &mut self,
        project_id: &str,
        request_seq: Option<u64>,
        result: Result<AfReviewMutationResponse, AfReviewApiError>,
    ) {
        let lang = self.display_lang;
        if project_id != self.selected_project_id {
            return;
        }
        if let Some(seq) = request_seq
            && (self.active_mutation_seq != Some(seq) || seq != self.mutation_seq)
        {
            return;
        }
        self.active_mutation_seq = None;
        self.saving = false;
        self.pending_floor_confirm = None;
        match result {
            Ok(res) if !res.ok => {
                self.policy_error = Some(FormattedReviewPolicyError {
                    code: "mutation_refused".to_string(),
                    title: lang
                        .text(
                            "독립 승인 하한을 변경하지 못했습니다",
                            "Couldn't change the independent approval minimum",
                        )
                        .to_string(),
                    detail: lang
                        .text(
                            "서버가 하한 변경 완료(ok=true)를 확인하지 않았습니다.",
                            "The server didn't confirm the minimum change (ok=true).",
                        )
                        .to_string(),
                    is_conflict: false,
                    is_kit_too_old: false,
                });
            }
            Ok(res) => {
                self.status_seq = self.status_seq.wrapping_add(1);
                self.active_status_seq = None;
                self.loading = false;
                self.pending_refresh_mode = RefreshDraftMode::KeepRevision;
                self.status = Some(res.status);
                self.loaded_project_id = Some(project_id.to_string());
                self.policy_error = None;
                self.save_success_msg = Some(
                    lang.text(
                        "독립 승인 하한을 변경했습니다.",
                        "Changed the independent approval minimum.",
                    )
                    .to_string(),
                );
            }
            Err(err) => {
                self.policy_error = Some(format_review_policy_error(&err, lang));
            }
        }
    }
}

fn find_unit<'a>(status: &'a AfReviewStatusResponse, provider: &str) -> Option<&'a AfReviewUnit> {
    let target = normalize_provider_key(provider);
    status
        .units
        .iter()
        .find(|u| normalize_provider_key(&u.provider) == target)
}

fn cycle_required(current: &str, options: &[String]) -> Option<String> {
    if options.is_empty() {
        return None;
    }
    let next_idx = options
        .iter()
        .position(|opt| opt == current)
        .map(|ix| (ix + 1) % options.len())
        .unwrap_or(0);
    let next = &options[next_idx];
    if next == current && options.len() == 1 {
        return None;
    }
    Some(next.clone())
}

fn cycle_optional(current: Option<&str>, options: &[String]) -> Option<String> {
    match current {
        None => options.first().cloned(),
        Some(cur) => match options.iter().position(|o| o == cur) {
            Some(i) if i + 1 < options.len() => Some(options[i + 1].clone()),
            _ => None,
        },
    }
}

pub fn get_unit_account_options(
    unit: Option<&AfReviewUnit>,
    db_accounts: &[ProviderAccountWithStatus],
) -> Vec<ReviewAccountOption> {
    let Some(unit) = unit else {
        return vec![ReviewAccountOption {
            id: DEFAULT_ACCOUNT_ID.to_string(),
            label: DEFAULT_ACCOUNT_ID.to_string(),
        }];
    };
    let provider = normalize_provider_key(&unit.provider);
    let mut label_by_id: HashMap<String, String> = HashMap::new();
    let mut ordered_db_ids: Vec<String> = Vec::new();
    for item in db_accounts {
        if normalize_provider_key(&item.account.provider_kind) != provider {
            continue;
        }
        if !item.account.enabled || item.account.archived_at.is_some() {
            continue;
        }
        if !label_by_id.contains_key(&item.account.id) {
            ordered_db_ids.push(item.account.id.clone());
        }
        label_by_id.insert(item.account.id.clone(), item.account.label.clone());
    }
    if let Some(account_ids) = &unit.account_ids {
        return account_ids
            .iter()
            .enumerate()
            .map(|(idx, id)| ReviewAccountOption {
                id: id.clone(),
                label: label_by_id
                    .get(id)
                    .cloned()
                    .or_else(|| unit.account_labels.get(idx).cloned())
                    .unwrap_or_else(|| id.clone()),
            })
            .collect();
    }
    if !ordered_db_ids.is_empty() {
        return ordered_db_ids
            .into_iter()
            .map(|id| ReviewAccountOption {
                label: label_by_id.get(&id).cloned().unwrap_or_else(|| id.clone()),
                id,
            })
            .collect();
    }
    vec![ReviewAccountOption {
        id: DEFAULT_ACCOUNT_ID.to_string(),
        label: unit
            .account_labels
            .first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_ACCOUNT_ID.to_string()),
    }]
}

pub fn get_models_for_provider<'a>(
    status: &'a AfReviewStatusResponse,
    provider: &str,
) -> &'a [AfReviewModelOption] {
    let key = normalize_provider_key(provider);
    status
        .available_models
        .get(&key)
        .or_else(|| status.available_models.get(provider))
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn get_efforts_for_model(
    status: &AfReviewStatusResponse,
    provider: &str,
    model_id: Option<&str>,
    allow_effort_max: bool,
) -> Vec<String> {
    let key = normalize_provider_key(provider);
    let supports_effort = status
        .supports_effort
        .get(&key)
        .or_else(|| status.supports_effort.get(provider))
        .copied()
        .unwrap_or(false);
    if !supports_effort {
        return Vec::new();
    }
    let models = get_models_for_provider(status, &key);
    let found = match model_id {
        Some(mid) if !mid.trim().is_empty() => models.iter().find(|m| m.id == mid),
        _ => models.first(),
    };
    let raw: Vec<String> = match found {
        Some(model) => model.efforts.clone(),
        None => vec!["low".to_string(), "medium".to_string(), "high".to_string()],
    };
    raw.into_iter()
        .filter(|eff| allow_effort_max || eff.trim() != "max")
        .collect()
}

fn default_candidate_for_provider(
    status: &AfReviewStatusResponse,
    provider: &str,
    db_accounts: &[ProviderAccountWithStatus],
    preferred_account_id: Option<&str>,
) -> ReviewCandidate {
    let unit = find_unit(status, provider);
    let account_options = get_unit_account_options(unit, db_accounts);
    let has_explicit_empty = unit
        .and_then(|u| u.account_ids.as_ref())
        .is_some_and(Vec::is_empty);
    let account_id = preferred_account_id
        .filter(|pref| account_options.iter().any(|opt| opt.id == *pref))
        .map(ToString::to_string)
        .or_else(|| account_options.first().map(|opt| opt.id.clone()))
        .unwrap_or_else(|| {
            if has_explicit_empty {
                String::new()
            } else {
                DEFAULT_ACCOUNT_ID.to_string()
            }
        });
    let models = get_models_for_provider(status, provider);
    let first_model = models.first();
    let efforts = get_efforts_for_model(status, provider, first_model.map(|m| m.id.as_str()), true);
    let default_effort = first_model
        .and_then(|m| m.default_effort.as_ref())
        .filter(|eff| efforts.iter().any(|allowed| allowed == *eff))
        .cloned();
    ReviewCandidate {
        provider: unit
            .map(|u| u.provider.clone())
            .unwrap_or_else(|| provider.to_string()),
        account_id,
        model: first_model.map(|m| m.id.clone()),
        effort: default_effort,
    }
}

fn default_provider_for_new_slot(
    status: &AfReviewStatusResponse,
    existing_slots: &[ReviewSlot],
) -> String {
    let usable: Vec<&AfReviewUnit> = status.units.iter().filter(|u| u.usable).collect();
    let pool: Vec<&AfReviewUnit> = if usable.is_empty() {
        status.units.iter().collect()
    } else {
        usable
    };
    let used: HashSet<String> = existing_slots
        .iter()
        .map(|slot| normalize_provider_key(&slot.primary.provider))
        .collect();
    pool.iter()
        .find(|u| !used.contains(&normalize_provider_key(&u.provider)))
        .or_else(|| pool.first())
        .map(|u| u.provider.clone())
        .unwrap_or_default()
}

fn next_slot_id(existing_slots: &[ReviewSlot]) -> String {
    let used: HashSet<&str> = existing_slots.iter().map(|s| s.id.as_str()).collect();
    for idx in 1..=(existing_slots.len() + 32) {
        let candidate = format!("slot-{idx}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
    }
    format!("slot-{}", existing_slots.len() + 1)
}

pub fn draft_from_review_status(
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> CodeReviewPolicyDraft {
    let min_cap = status.resolved_min_rounds();
    let max_cap = status.resolved_max_rounds();
    let clamp_rounds = |value: u8| value.clamp(min_cap, max_cap);

    if let Some(policy) = status.policy.as_ref()
        && !policy.slots.is_empty()
    {
        return CodeReviewPolicyDraft {
            revision: status.revision.clone().or_else(|| policy.revision.clone()),
            parallel: policy.parallel,
            max_rounds: clamp_rounds(policy.max_rounds),
            slots: policy.slots.clone(),
        };
    }

    if !status.declared.slots.is_empty() {
        let slots = status
            .declared
            .slots
            .iter()
            .enumerate()
            .map(|(idx, declared)| {
                let unit = find_unit(status, &declared.provider);
                let accounts = get_unit_account_options(unit, db_accounts);
                let has_explicit_empty = unit
                    .and_then(|u| u.account_ids.as_ref())
                    .is_some_and(Vec::is_empty);
                let account_id = accounts.first().map(|a| a.id.clone()).unwrap_or_else(|| {
                    if has_explicit_empty {
                        String::new()
                    } else {
                        DEFAULT_ACCOUNT_ID.to_string()
                    }
                });
                ReviewSlot {
                    id: format!("slot-{}", idx + 1),
                    primary: ReviewCandidate {
                        provider: declared.provider.clone(),
                        account_id,
                        model: declared.model.clone(),
                        effort: declared.effort.clone(),
                    },
                    backups: Vec::new(),
                }
            })
            .collect();
        return CodeReviewPolicyDraft {
            revision: status.revision.clone(),
            parallel: status.declared.max_parallel > 1,
            max_rounds: clamp_rounds(3),
            slots,
        };
    }

    let provider = default_provider_for_new_slot(status, &[]);
    CodeReviewPolicyDraft {
        revision: status.revision.clone(),
        parallel: false,
        max_rounds: clamp_rounds(3),
        slots: vec![ReviewSlot {
            id: "slot-1".to_string(),
            primary: default_candidate_for_provider(status, &provider, db_accounts, None),
            backups: Vec::new(),
        }],
    }
}

fn clean_candidate(candidate: &ReviewCandidate) -> ReviewCandidate {
    let model = candidate
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let effort = candidate
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    ReviewCandidate {
        provider: candidate.provider.trim().to_string(),
        account_id: candidate.account_id.trim().to_string(),
        model,
        effort,
    }
}

pub fn get_draft_account_blockers(
    draft: &CodeReviewPolicyDraft,
    status: &AfReviewStatusResponse,
    lang: NaraDisplayLang,
) -> Vec<String> {
    let mut blockers = Vec::new();
    let mut check_candidate = |label: String, candidate: &ReviewCandidate| {
        let unit = find_unit(status, &candidate.provider);
        let explicitly_empty = unit
            .and_then(|u| u.account_ids.as_ref())
            .is_some_and(Vec::is_empty);
        if explicitly_empty
            || candidate.provider.trim().is_empty()
            || candidate.account_id.trim().is_empty()
        {
            let provider_label = if candidate.provider.trim().is_empty() {
                lang.text("프로바이더 없음", "No provider")
            } else {
                candidate.provider.as_str()
            };
            blockers.push(format!("{label} ({provider_label})"));
        }
    };
    for slot in &draft.slots {
        check_candidate(slot.id.clone(), &slot.primary);
        for (idx, backup) in slot.backups.iter().enumerate() {
            check_candidate(
                lang_format!(lang, "{} 대체 #{}", "{} backup #{}", slot.id, idx + 1),
                backup,
            );
        }
    }
    blockers
}

pub fn build_update_policy_payload(
    project_id: &str,
    draft: &CodeReviewPolicyDraft,
) -> UpdateAfReviewPolicyRequest {
    let revision = draft
        .revision
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let policy = ReviewPolicy {
        revision: revision.clone(),
        parallel: draft.parallel,
        max_rounds: draft.max_rounds,
        slots: draft
            .slots
            .iter()
            .map(|slot| ReviewSlot {
                id: slot.id.trim().to_string(),
                primary: clean_candidate(&slot.primary),
                backups: slot.backups.iter().map(clean_candidate).collect(),
            })
            .collect(),
    };
    UpdateAfReviewPolicyRequest {
        project_id: project_id.to_string(),
        revision,
        policy,
    }
}

pub fn add_reviewer_slot(
    draft: &CodeReviewPolicyDraft,
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> CodeReviewPolicyDraft {
    let provider = default_provider_for_new_slot(status, &draft.slots);
    let unit = find_unit(status, &provider);
    let account_options = get_unit_account_options(unit, db_accounts);
    let used_keys: HashSet<String> = draft
        .slots
        .iter()
        .map(|s| {
            format!(
                "{}:{}",
                normalize_provider_key(&s.primary.provider),
                s.primary.account_id
            )
        })
        .collect();
    let unused_account = account_options.iter().find(|acc| {
        !used_keys.contains(&format!("{}:{}", normalize_provider_key(&provider), acc.id))
    });
    let primary = default_candidate_for_provider(
        status,
        &provider,
        db_accounts,
        unused_account.map(|a| a.id.as_str()),
    );
    let mut next = draft.clone();
    next.slots.push(ReviewSlot {
        id: next_slot_id(&draft.slots),
        primary,
        backups: Vec::new(),
    });
    next
}

pub fn remove_reviewer_slot(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
) -> CodeReviewPolicyDraft {
    if draft.slots.len() <= 1 || slot_index >= draft.slots.len() {
        return draft.clone();
    }
    let mut next = draft.clone();
    next.slots.remove(slot_index);
    next
}

fn patch_candidate(
    current: &ReviewCandidate,
    patch: CandidatePatch,
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> ReviewCandidate {
    let next_provider = patch.provider.unwrap_or_else(|| current.provider.clone());
    if normalize_provider_key(&next_provider) != normalize_provider_key(&current.provider) {
        return default_candidate_for_provider(status, &next_provider, db_accounts, None);
    }
    let next_model = match patch.model {
        Some(explicit) => explicit.filter(|s| !s.trim().is_empty()),
        None => current.model.clone(),
    };
    let valid_efforts = get_efforts_for_model(status, &next_provider, next_model.as_deref(), true);
    let raw_effort = match patch.effort {
        Some(explicit) => explicit.filter(|s| !s.trim().is_empty()),
        None => current.effort.clone(),
    };
    let next_effort = raw_effort.filter(|eff| valid_efforts.iter().any(|allowed| allowed == eff));
    ReviewCandidate {
        provider: next_provider,
        account_id: patch
            .account_id
            .unwrap_or_else(|| current.account_id.clone()),
        model: next_model,
        effort: next_effort,
    }
}

pub fn update_slot_primary(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
    patch: CandidatePatch,
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> CodeReviewPolicyDraft {
    let mut next = draft.clone();
    if let Some(slot) = next.slots.get_mut(slot_index) {
        slot.primary = patch_candidate(&slot.primary, patch, status, db_accounts);
    }
    next
}

pub fn add_slot_backup(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> CodeReviewPolicyDraft {
    let Some(target) = draft.slots.get(slot_index) else {
        return draft.clone();
    };
    let mut existing_keys = HashSet::new();
    existing_keys.insert(format!(
        "{}:{}",
        normalize_provider_key(&target.primary.provider),
        target.primary.account_id
    ));
    for backup in &target.backups {
        existing_keys.insert(format!(
            "{}:{}",
            normalize_provider_key(&backup.provider),
            backup.account_id
        ));
    }
    let usable: Vec<&AfReviewUnit> = status.units.iter().filter(|u| u.usable).collect();
    let pool: Vec<&AfReviewUnit> = if usable.is_empty() {
        status.units.iter().collect()
    } else {
        usable
    };
    let mut chosen: Option<ReviewCandidate> = None;
    'outer: for unit in &pool {
        for acc in get_unit_account_options(Some(unit), db_accounts) {
            let key = format!("{}:{}", normalize_provider_key(&unit.provider), acc.id);
            if !existing_keys.contains(&key) {
                chosen = Some(default_candidate_for_provider(
                    status,
                    &unit.provider,
                    db_accounts,
                    Some(&acc.id),
                ));
                break 'outer;
            }
        }
    }
    let candidate = chosen.unwrap_or_else(|| {
        let fallback_provider = pool
            .first()
            .map(|u| u.provider.as_str())
            .unwrap_or(target.primary.provider.as_str());
        default_candidate_for_provider(status, fallback_provider, db_accounts, None)
    });
    let mut next = draft.clone();
    if let Some(slot) = next.slots.get_mut(slot_index) {
        slot.backups.push(candidate);
    }
    next
}

pub fn update_slot_backup(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
    backup_index: usize,
    patch: CandidatePatch,
    status: &AfReviewStatusResponse,
    db_accounts: &[ProviderAccountWithStatus],
) -> CodeReviewPolicyDraft {
    let mut next = draft.clone();
    if let Some(backup) = next
        .slots
        .get_mut(slot_index)
        .and_then(|s| s.backups.get_mut(backup_index))
    {
        *backup = patch_candidate(backup, patch, status, db_accounts);
    }
    next
}

pub fn move_slot_backup(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
    backup_index: usize,
    move_up: bool,
) -> CodeReviewPolicyDraft {
    let Some(slot) = draft.slots.get(slot_index) else {
        return draft.clone();
    };
    if backup_index >= slot.backups.len() {
        return draft.clone();
    }
    let swap_index = if move_up {
        if backup_index == 0 {
            return draft.clone();
        }
        backup_index - 1
    } else {
        if backup_index + 1 >= slot.backups.len() {
            return draft.clone();
        }
        backup_index + 1
    };
    let mut next = draft.clone();
    if let Some(slot_mut) = next.slots.get_mut(slot_index) {
        slot_mut.backups.swap(backup_index, swap_index);
    }
    next
}

pub fn remove_slot_backup(
    draft: &CodeReviewPolicyDraft,
    slot_index: usize,
    backup_index: usize,
) -> CodeReviewPolicyDraft {
    let mut next = draft.clone();
    if let Some(slot) = next.slots.get_mut(slot_index)
        && backup_index < slot.backups.len()
    {
        slot.backups.remove(backup_index);
    }
    next
}

pub fn format_subscription_tier(
    usable_account_count: usize,
    lang: NaraDisplayLang,
) -> ReviewSubscriptionSummary {
    if usable_account_count == 0 {
        return ReviewSubscriptionSummary {
            tier: ReviewSubscriptionTier::Zero,
            label: lang.text("구독 0개", "0 subscriptions").to_string(),
            summary: lang.text("사용 가능한 리뷰어 구독이 없습니다. 프로바이더 계정을 연결한 뒤 리뷰 정책을 저장하세요.", "No reviewer subscription is available. Connect a provider account, then save the review policy.")
                .to_string(),
            tone: StatusTone::Failed,
        };
    }
    if usable_account_count == 1 {
        return ReviewSubscriptionSummary {
            tier: ReviewSubscriptionTier::Single,
            label: lang.text("단일 구독 (1개)", "Single subscription (1)").to_string(),
            summary: lang.text("단일 구독으로 순차 또는 단일 슬롯 리뷰를 구성할 수 있습니다. 단일 슬롯의 실제 동시성은 항상 1입니다.", "One subscription can run sequential or single-slot reviews. A single slot always runs one review at a time.")
                .to_string(),
            tone: StatusTone::Needs,
        };
    }
    ReviewSubscriptionSummary {
        tier: ReviewSubscriptionTier::Multi,
        label: lang_format!(lang, "복수 구독 ({usable_account_count}개)", "Multiple subscriptions ({usable_account_count})"),
        summary:
            lang.text("복수 구독을 슬롯별 주 후보와 명시적 대체 후보로 배치해 병렬 리뷰를 실행할 수 있습니다.", "You can run parallel reviews by assigning subscriptions to slots as primary and explicit backup reviewers.")
                .to_string(),
        tone: StatusTone::Done,
    }
}

pub fn format_lock_reasons(status: &AfReviewStatusResponse, lang: NaraDisplayLang) -> Vec<String> {
    let mut reasons = Vec::new();
    if !status.supports_policy_config {
        reasons.push(
            lang.text("프로젝트 kit가 afdesk/9 확장 정책을 지원하지 않아 저장이 잠겨 있습니다.", "Saving is locked because the project kit doesn't support the afdesk/9 extended policy.").to_string(),
        );
    }
    if status.usable_count == 0 {
        reasons
            .push(lang.text("사용 가능한 리뷰어 구독이 0개이므로 병렬 전환과 실행이 제한됩니다.", "There are 0 usable reviewer subscriptions, so switching to parallel and running are limited.").to_string());
    }
    if status.stack_conflict {
        reasons.push(
            lang.text("스택별 리뷰 정책이 서로 달라 통합 저장 전까지 af start가 거부됩니다.", "Review policies differ by stack, so af start is refused until you save one combined policy.").to_string(),
        );
    }
    if let Some(err) = status
        .policy_parse_error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        reasons.push(lang_format!(
            lang,
            "정책 해석 오류: {err}",
            "Policy parse error: {err}"
        ));
    }
    if let Some(degraded) = status
        .degraded_reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        reasons.push(lang_format!(
            lang,
            "축소 상태 사유: {degraded}",
            "Reduced mode reason: {degraded}"
        ));
    }
    reasons
}

fn classify_window_limit(
    window: &RateLimitWindow,
    lang: NaraDisplayLang,
) -> Option<ReviewLifecycleBadge> {
    if window.status == "ok" || window.stale {
        return None;
    }
    let id = window.window_id.to_ascii_lowercase();
    let is_five_hour = id.contains("5h") || id.contains("five") || id.contains("session");
    let is_weekly = id.contains("week") || id.contains("7d");
    if !is_five_hour && !is_weekly {
        return None;
    }
    let reset_note = match window.resets_at.as_deref() {
        Some(ts) if !ts.trim().is_empty() => {
            lang_format!(lang, "다음 조회 기준 {ts}", "Next check at {ts}")
        }
        _ => lang
            .text("초기화 시각 미확인", "Reset time unknown")
            .to_string(),
    };
    let pct = match window.used_percent {
        Some(used) => lang_format!(lang, "사용 {}%", "{}% used", used.round() as i64),
        None => lang
            .text("한도 상태 보고됨", "Limit state reported")
            .to_string(),
    };
    let is_limited = window.status == "limited";
    Some(ReviewLifecycleBadge {
        kind: if is_five_hour {
            ReviewLifecycleKind::Quota5h
        } else {
            ReviewLifecycleKind::QuotaWeekly
        },
        label: match (is_five_hour, is_limited) {
            (true, true) => lang
                .text("5시간 한도 소진", "5-hour limit used up")
                .to_string(),
            (true, false) => lang
                .text("5시간 한도 임박", "5-hour limit close")
                .to_string(),
            (false, true) => lang
                .text("주간 한도 소진", "Weekly limit used up")
                .to_string(),
            (false, false) => lang
                .text("주간 한도 임박", "Weekly limit close")
                .to_string(),
        },
        detail: Some(format!("{pct} · {reset_note}")),
        tone: if is_limited {
            StatusTone::Failed
        } else {
            StatusTone::Needs
        },
    })
}

pub fn classify_unit_lifecycle_badges(
    unit: &AfReviewUnit,
    accounts: &[ProviderAccountWithStatus],
    windows: &[RateLimitWindow],
    project_held: bool,
    active_run_reviews: &[&AfBoardRunReview],
    lang: NaraDisplayLang,
) -> Vec<ReviewLifecycleBadge> {
    let provider = normalize_provider_key(&unit.provider);
    let mut badges: Vec<ReviewLifecycleBadge> = Vec::new();
    let mut seen: HashSet<ReviewLifecycleKind> = HashSet::new();

    let matching_accounts: Vec<&ProviderAccountWithStatus> = accounts
        .iter()
        .filter(|a| normalize_provider_key(&a.account.provider_kind) == provider)
        .collect();

    for window in windows
        .iter()
        .filter(|w| normalize_provider_key(&w.provider) == provider)
        .chain(
            matching_accounts
                .iter()
                .flat_map(|a| a.status.quota_snapshot.windows.iter()),
        )
    {
        if let Some(badge) = classify_window_limit(window, lang)
            && seen.insert(badge.kind)
        {
            badges.push(badge);
        }
    }

    let unit_reason = unit
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_auth_lost = unit.logged_in == Some(false)
        || matches!(unit_reason, Some("logged_out" | "no_credential"))
        || matching_accounts.iter().any(|a| {
            matches!(
                a.status.auth_state,
                AccountAuthState::NotConnected
                    | AccountAuthState::NeedsLogin
                    | AccountAuthState::MissingKey
                    | AccountAuthState::Error
            )
        });
    let has_reauth = matching_accounts
        .iter()
        .any(|a| a.status.auth_state == AccountAuthState::Expiring);
    let has_cancelled = matching_accounts
        .iter()
        .any(|a| a.account.archived_at.is_some() || !a.account.enabled);

    if has_cancelled {
        seen.insert(ReviewLifecycleKind::Cancelled);
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::Cancelled,
            label: lang.text("취소·비활성 계정", "Canceled or disabled account").to_string(),
            detail: Some(
                lang.text("비활성화되었거나 해제된 계정으로 이전 응답은 채택되지 않습니다.", "This account was disabled or disconnected, so its earlier responses aren't used.").to_string(),
            ),
            tone: StatusTone::Idle,
        });
    }
    if has_auth_lost {
        seen.insert(ReviewLifecycleKind::AuthLost);
        let detail = match unit_reason {
            Some(raw) => lang_format!(lang,
                "인증이 해제되었거나 로그인 확인이 필요합니다. 재인증 후 새 시도로만 채택됩니다. ({raw})", "The sign-in was removed or needs checking. Only new attempts after signing in again count. ({raw})"
            ),
            None => {
                lang.text("인증이 해제되었거나 로그인 확인이 필요합니다. 재인증 후 새 시도로만 채택됩니다.", "The sign-in was removed or needs checking. Only new attempts after signing in again count.")
                    .to_string()
            }
        };
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::AuthLost,
            label: lang.text("권한 상실", "Access lost").to_string(),
            detail: Some(detail),
            tone: StatusTone::Failed,
        });
    } else if has_reauth {
        seen.insert(ReviewLifecycleKind::Reauth);
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::Reauth,
            label: lang.text("재인증 필요", "Sign-in needed").to_string(),
            detail: Some(
                lang.text(
                    "로그인 만료가 임박해 재인증이 필요합니다.",
                    "The sign-in expires soon, so you need to sign in again.",
                )
                .to_string(),
            ),
            tone: StatusTone::Needs,
        });
    }

    for rev in active_run_reviews {
        for slot in &rev.slots {
            if normalize_provider_key(&slot.reviewer) != provider {
                continue;
            }
            let verdict = slot.verdict.as_deref().unwrap_or("").to_ascii_lowercase();
            if (verdict.contains("fallback") || verdict.contains("failover"))
                && seen.insert(ReviewLifecycleKind::FailingOver)
            {
                badges.push(ReviewLifecycleBadge {
                    kind: ReviewLifecycleKind::FailingOver,
                    label: lang.text("대체 중", "Using backup").to_string(),
                    detail: Some(
                        lang.text(
                            "지정된 대체 후보 순서대로 새 시도를 진행 중입니다.",
                            "A new attempt is running in the backup order you set.",
                        )
                        .to_string(),
                    ),
                    tone: StatusTone::Running,
                });
            } else if verdict.contains("cancel") && seen.insert(ReviewLifecycleKind::Cancelled) {
                badges.push(ReviewLifecycleBadge {
                    kind: ReviewLifecycleKind::Cancelled,
                    label: lang.text("시도 취소됨", "Attempt canceled").to_string(),
                    detail: Some(
                        lang.text(
                            "취소된 시도는 승인으로 집계되지 않습니다.",
                            "A canceled attempt doesn't count as an approval.",
                        )
                        .to_string(),
                    ),
                    tone: StatusTone::Idle,
                });
            } else if (verdict.contains("hold") || verdict.contains("wait"))
                && seen.insert(ReviewLifecycleKind::Held)
            {
                badges.push(ReviewLifecycleBadge {
                    kind: ReviewLifecycleKind::Held,
                    label: lang.text("보류 중", "On hold").to_string(),
                    detail: Some(
                        lang.text(
                            "한도 확인 또는 대체 후보 대기로 보류 상태입니다.",
                            "On hold while waiting for a limit check or a backup reviewer.",
                        )
                        .to_string(),
                    ),
                    tone: StatusTone::Needs,
                });
            }
        }
    }

    if project_held && seen.insert(ReviewLifecycleKind::Held) {
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::Held,
            label: lang.text("보류", "On hold").to_string(),
            detail: Some(
                lang.text(
                    "프로젝트 또는 전체 보류 상태에서는 새 리뷰 시도를 시작하지 않습니다.",
                    "New review attempts don't start while the project or everything is on hold.",
                )
                .to_string(),
            ),
            tone: StatusTone::Refusal,
        });
    }

    if badges.is_empty() && unit.usable {
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::Resume,
            label: lang.text("재개·실행 가능", "Ready to run").to_string(),
            detail: Some(
                lang.text(
                    "소유자 계정과 샌드박스 조건이 확인되어 바로 검토할 수 있습니다.",
                    "The owner's account and sandbox are confirmed, so a review can start now.",
                )
                .to_string(),
            ),
            tone: StatusTone::Done,
        });
    } else if badges.is_empty() && !unit.usable {
        let reason_key = unit_reason.unwrap_or(if unit.disabled { "disabled" } else { "unknown" });
        let reason_ko = match reason_key {
            "disabled" => lang.text(
                "설정에서 비활성화된 프로바이더입니다.",
                "This provider is turned off in Settings.",
            ),
            "not_pinned" => lang.text(
                "프로젝트 kit에 고정(pinned)되지 않아 리뷰어로 실행할 수 없습니다.",
                "It isn't pinned in the project kit, so it can't run as a reviewer.",
            ),
            "no_launcher" => lang.text(
                "프로바이더 실행기(CLI)가 확인되지 않았습니다.",
                "The provider's launcher (CLI) wasn't found.",
            ),
            "no_backend" => lang.text(
                "샌드박스 실행 백엔드가 준비되지 않았습니다.",
                "The sandbox backend isn't ready.",
            ),
            "unknown" => lang.text(
                "프로바이더 실행 가능 여부를 확인할 수 없습니다.",
                "Can't tell whether this provider can run.",
            ),
            _ => lang.text("리뷰어 실행 조건 미충족", "Reviewer conditions not met"),
        };
        badges.push(ReviewLifecycleBadge {
            kind: ReviewLifecycleKind::Unavailable,
            label: lang.text("사용 불가", "Unavailable").to_string(),
            detail: Some(format!("{reason_ko} ({reason_key})")),
            tone: StatusTone::Idle,
        });
    }

    badges
}

pub fn format_review_policy_error(
    err: &AfReviewApiError,
    lang: NaraDisplayLang,
) -> FormattedReviewPolicyError {
    let code = err.code_str().to_string();
    let raw_message = err.message.clone();
    match code.as_str() {
        "kit_too_old" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "구버전 kit에서는 확장 리뷰 정책을 저장할 수 없습니다",
                    "An older kit can't save the extended review policy",
                )
                .to_string(),
            detail: lang_format!(
                lang,
                "프로젝트 kit에 afdesk/9 지원이 필요합니다. ({raw_message})",
                "The project kit needs afdesk/9 support. ({raw_message})"
            ),
            is_conflict: false,
            is_kit_too_old: true,
        },
        "review_revision_conflict" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "다른 기기나 세션에서 리뷰 정책이 먼저 변경되었습니다",
                    "The review policy was changed first on another device or session",
                )
                .to_string(),
            detail: lang_format!(
                lang,
                "입력 중인 초안은 덮어쓰지 않고 유지했습니다. 최신 판을 다시 불러온 뒤 반영하세요. ({raw_message})",
                "Your draft was kept and not overwritten. Reload the latest version, then apply your changes. ({raw_message})"
            ),
            is_conflict: true,
            is_kit_too_old: false,
        },
        "stack_conflict" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "스택별 리뷰 정책이 서로 다릅니다",
                    "Review policies differ by stack",
                )
                .to_string(),
            detail: lang_format!(
                lang,
                "모든 스택이 같은 정책을 가리키도록 최신 정책을 확인한 뒤 전체 정책을 다시 저장하세요. ({raw_message})",
                "Check the latest policy and save the whole policy again so every stack uses the same one. ({raw_message})"
            ),
            is_conflict: true,
            is_kit_too_old: false,
        },
        "review_policy_required" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "확장 정책을 지원하는 실행기가 필요합니다",
                    "A launcher that supports the extended policy is needed",
                )
                .to_string(),
            detail: raw_message,
            is_conflict: false,
            is_kit_too_old: true,
        },
        "unauthorized_account" => FormattedReviewPolicyError {
            code,
            title: lang
                .text("허용되지 않은 계정입니다", "This account isn't allowed")
                .to_string(),
            detail: lang_format!(
                lang,
                "소유자에게 허용된 실행기 계정만 선택할 수 있습니다. ({raw_message})",
                "You can only choose launcher accounts allowed for the owner. ({raw_message})"
            ),
            is_conflict: false,
            is_kit_too_old: false,
        },
        "duplicate_primary_candidate" | "duplicate_slot_candidate" | "duplicate_slot_id" => {
            FormattedReviewPolicyError {
                code,
                title: lang
                    .text(
                        "중복된 슬롯 또는 리뷰어 후보가 있습니다",
                        "There are duplicate slots or reviewers",
                    )
                    .to_string(),
                detail: raw_message,
                is_conflict: false,
                is_kit_too_old: false,
            }
        }
        "unsupported_combination" | "invalid_model" | "invalid_effort" => {
            FormattedReviewPolicyError {
                code,
                title: lang
                    .text(
                        "실행기에서 지원하지 않는 모델 또는 추론 강도 조합입니다",
                        "The launcher doesn't support this model or reasoning effort",
                    )
                    .to_string(),
                detail: raw_message,
                is_conflict: false,
                is_kit_too_old: false,
            }
        }
        _ => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "리뷰 정책을 저장하지 못했습니다",
                    "Couldn't save the review policy",
                )
                .to_string(),
            detail: raw_message,
            is_conflict: false,
            is_kit_too_old: false,
        },
    }
}

pub fn format_review_refresh_error(
    err: &AfReviewApiError,
    lang: NaraDisplayLang,
) -> FormattedReviewPolicyError {
    let code = err.code_str().to_string();
    let raw_message = err.message.clone();
    match code.as_str() {
        "kit_too_old" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "구버전 kit에서 리뷰 상태를 확인할 수 없습니다",
                    "An older kit can't show the review status",
                )
                .to_string(),
            detail: lang_format!(
                lang,
                "프로젝트 kit에 afdesk/9 지원이 필요합니다. ({raw_message})",
                "The project kit needs afdesk/9 support. ({raw_message})"
            ),
            is_conflict: false,
            is_kit_too_old: true,
        },
        "stack_conflict" => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "스택별 리뷰 정책이 서로 다릅니다",
                    "Review policies differ by stack",
                )
                .to_string(),
            detail: lang_format!(
                lang,
                "모든 스택이 같은 정책을 가리키도록 최신 정책을 확인한 뒤 전체 정책을 다시 저장하세요. ({raw_message})",
                "Check the latest policy and save the whole policy again so every stack uses the same one. ({raw_message})"
            ),
            is_conflict: true,
            is_kit_too_old: false,
        },
        _ => FormattedReviewPolicyError {
            code,
            title: lang
                .text(
                    "리뷰 상태를 다시 불러오지 못했습니다",
                    "Couldn't reload the review status",
                )
                .to_string(),
            detail: raw_message,
            is_conflict: false,
            is_kit_too_old: false,
        },
    }
}

fn section_card(title: &str, subtitle: &str, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(subtitle.to_string()),
                ),
        )
}

pub(crate) fn chip_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
    palette: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    let (fg, bg, border_color) = if active {
        (
            rgb(palette.ember),
            palette.tint_bg(palette.ember),
            palette.tint_border(palette.ember),
        )
    } else if disabled {
        (rgb(palette.fg4), rgb(palette.s2), rgba(palette.line))
    } else {
        (rgb(palette.fg2), rgb(palette.s2), rgba(palette.line2))
    };
    let el = div()
        .id(id.into())
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .text_size(px(type_scale::XS2))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .child(label.into());
    if disabled {
        el
    } else {
        el.cursor_pointer().hover(|s| s.bg(rgb(palette.s3)))
    }
}

fn primary_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    enabled: bool,
    palette: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    let (bg, fg) = primary_action_style(palette, enabled);
    let el = div()
        .id(id.into())
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(rgba(if enabled { palette.line2 } else { palette.line }))
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(label.into());
    if enabled {
        el.cursor_pointer().hover(|s| s.shadow(palette.lift_2()))
    } else {
        el
    }
}

fn tone_well(
    id: impl Into<SharedString>,
    tone: StatusTone,
    title: impl Into<SharedString>,
    detail: Option<String>,
    palette: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    let (fg, bg, border_color) = palette.badge_colors(tone);
    div()
        .id(id.into())
        .w_full()
        .p(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(title.into()),
        )
        .when_some(detail, |el, text| {
            el.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(text),
            )
        })
}

fn wrap_row_fit() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U))
}

fn badge_glyph(tone: StatusTone) -> &'static str {
    match tone {
        StatusTone::Done => "✓",
        StatusTone::Failed | StatusTone::Refusal => "!",
        StatusTone::Needs => "●",
        StatusTone::Running => "◐",
        _ => "•",
    }
}

pub struct CodeReviewRenderInputs<'a> {
    pub state: &'a CodeReviewSettingsState,
    pub projects: &'a [Project],
    pub af_state: Option<&'a AfState>,
    pub capabilities: Option<&'a Capabilities>,
    pub palette: &'static ThemePalette,
}

pub fn render_code_review_settings<T: 'static>(
    inputs: CodeReviewRenderInputs<'_>,
    callbacks: CodeReviewCallbacks,
    cx: &mut Context<T>,
    access_state: impl Fn(&mut T) -> &mut CodeReviewSettingsState + Copy + 'static,
    read_caps: impl Fn(&T) -> Option<Capabilities> + Copy + 'static,
) -> AnyElement {
    let lang = inputs.state.display_lang;
    let palette = inputs.palette;
    let caps = inputs.capabilities;
    let parallel_available = is_capability_available(caps, CapabilityId::AfParallelReview);

    if !parallel_available {
        let reason_text = match resolve_capability_state(caps, CapabilityId::AfParallelReview) {
            Some(CapabilityState::Unavailable { reason }) => capability_reason(reason, lang),
            None => lang.text("서버 기능 확인 중", "Checking server features"),
            Some(CapabilityState::Available) => lang.text("사용 가능", "Available"),
        };
        return render_section_stack()
            .id("code-review-settings")
            .child(
                section_card(
                    lang.text("코드 리뷰", "Code review"),
                    lang.text("저장소별 병렬 리뷰 정책을 서버(af)에서 직접 조회하고 수정합니다.", "View and edit each repository's parallel review policy directly on the server (af)."),
                    palette,
                )
                .child(tone_well(
                    "code-review-capability-disabled",
                    StatusTone::Idle,
                    lang.text("병렬 코드 리뷰 설정이 아직 열려 있지 않습니다", "Parallel code review settings aren't open yet"),
                    Some(lang_format!(lang,
                        "연결된 Nara에서 af.parallel_review 기능이 활성화되면 이 화면에서 프로젝트별 리뷰 정책을 구성할 수 있습니다. ({reason_text})", "When af.parallel_review is enabled on the connected Nara, you can set review policies for each project here. ({reason_text})"
                    )),
                    palette,
                )),
            )
            .into_any_element();
    }

    let state = inputs.state;
    let project_options =
        CodeReviewSettingsState::resolve_project_options(inputs.projects, inputs.af_state);
    let active_project_id = state.selected_project_id.clone();
    let allow_effort_max = is_capability_available(caps, CapabilityId::AfEffortMax);

    let mut root = render_section_stack().id("code-review-settings");

    let mut project_card = section_card(
        lang.text("프로젝트 및 정책 상태", "Project and policy status"),
        lang.text(
            "저장소별 병렬 리뷰 정책을 서버(af)에서 직접 조회하고 수정합니다.",
            "View and edit each repository's parallel review policy directly on the server (af).",
        ),
        palette,
    );

    if project_options.is_empty() {
        project_card = project_card.child(tone_well(
            "code-review-no-projects",
            StatusTone::Idle,
            lang.text("등록된 프로젝트가 없습니다", "No projects registered"),
            Some(
                lang.text(
                    "프로젝트를 먼저 등록하면 코드 리뷰 정책과 리뷰어 슬롯을 구성할 수 있습니다.",
                    "Register a project first to set its code review policy and reviewer slots.",
                )
                .to_string(),
            ),
            palette,
        ));
        return root.child(project_card).into_any_element();
    }

    let mut project_row = render_wrap_row();
    for opt in &project_options {
        let is_selected = opt.id == active_project_id;
        let next_id = opt.id.clone();
        let load_cb = callbacks.on_load_status.clone();
        project_row = project_row.child(
            chip_button(
                format!("code-review-project-{}", opt.id),
                opt.name.clone(),
                is_selected,
                state.saving,
                palette,
            )
            .when(!is_selected && !state.saving, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    let cur_caps = read_caps(this);
                    if !is_capability_available(cur_caps.as_ref(), CapabilityId::AfParallelReview) {
                        return;
                    }
                    let st = access_state(this);
                    st.select_project_local(next_id.clone());
                    if let Some((pid, refresh, seq)) = st.begin_initial_load_if_needed() {
                        load_cb(cur_caps, pid, refresh, seq);
                    }
                    cx.notify();
                }))
            }),
        );
    }

    let refresh_cb = callbacks.on_load_status.clone();
    project_row = project_row.child(
        chip_button(
            "code-review-refresh-btn",
            if state.loading {
                lang.text("불러오는 중...", "Loading…")
            } else {
                lang.text("새로고침", "Refresh")
            },
            false,
            active_project_id.is_empty() || state.loading || state.saving,
            palette,
        )
        .when(
            !active_project_id.is_empty() && !state.loading && !state.saving,
            |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    let cur_caps = read_caps(this);
                    if !is_capability_available(cur_caps.as_ref(), CapabilityId::AfParallelReview) {
                        return;
                    }
                    if let Some((pid, refresh, seq)) =
                        access_state(this).begin_refresh(RefreshDraftMode::KeepRevision)
                    {
                        refresh_cb(cur_caps, pid, refresh, seq);
                    }
                    cx.notify();
                }))
            },
        ),
    );

    project_card = project_card.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(lang.text("대상 프로젝트", "Project")),
            )
            .child(project_row),
    );

    if let Some(load_err) = &state.load_error
        && state.status.is_none()
    {
        project_card = project_card.child(tone_well(
            "code-review-load-error",
            StatusTone::Failed,
            lang.text(
                "코드 리뷰 설정을 불러오지 못했습니다",
                "Couldn't load code review settings",
            ),
            Some(load_err.clone()),
            palette,
        ));
    } else if state.loading && state.status.is_none() {
        project_card = project_card.child(tone_well(
            "code-review-loading",
            StatusTone::Idle,
            lang.text(
                "서버(af)에서 프로젝트 리뷰 정책을 확인하는 중입니다.",
                "Checking the project's review policy on the server (af).",
            ),
            None,
            palette,
        ));
    }

    if let Some(status) = state.status.as_ref() {
        let draft = state.active_draft();
        let sub_tier = format_subscription_tier(status.usable_account_total(), lang);
        let effective_parallel = status.resolved_effective_max_parallel();
        let runner_cap = status.resolved_runner_max_parallel_cap();
        let independent_providers = status.resolved_independent_provider_count();
        let floor_label = if status.floor == ReviewFloor::Single.as_str() {
            lang.text("단일 하한", "single minimum")
        } else {
            lang.text("교차 제공자 하한", "cross-provider minimum")
        };
        let quorum_tone = if independent_providers as u64 >= status.required {
            StatusTone::Done
        } else {
            StatusTone::Needs
        };

        let mut summary_badges = render_wrap_row_tight()
            .id("code-review-subscription-summary")
            .child(status_pill(
                palette,
                badge_glyph(sub_tier.tone),
                sub_tier.label.clone(),
                sub_tier.tone,
            ))
            .child(status_pill(
                palette,
                "◐",
                lang_format!(
                    lang,
                    "실제 동시성 {effective_parallel} (실행기 상한 {runner_cap})",
                    "Actual parallel runs {effective_parallel} (launcher limit {runner_cap})"
                ),
                StatusTone::Running,
            ))
            .child(status_pill(
                palette,
                badge_glyph(quorum_tone),
                lang_format!(
                    lang,
                    "독립 제공자 {independent_providers} / 정족수 {} ({floor_label})",
                    "Independent providers {independent_providers} / quorum {} ({floor_label})",
                    status.required
                ),
                quorum_tone,
            ));

        if let Some(rev) = status
            .revision
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            summary_badges = summary_badges.child(status_pill(
                palette,
                "•",
                lang_format!(lang, "판 {rev}", "Version {rev}"),
                StatusTone::Idle,
            ));
        }

        project_card = project_card.child(summary_badges).child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(sub_tier.summary.clone()),
        );

        if draft.as_ref().is_some_and(|d| d.slots.len() == 1) {
            project_card = project_card.child(
                div()
                    .id("code-review-single-slot-notice")
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text(
                        "슬롯이 1개일 때는 병렬 켜짐 여부와 무관하게 실제 동시성 1로 실행됩니다.",
                        "With one slot, reviews run one at a time even when parallel is on.",
                    )),
            );
        }

        if sub_tier.tier == ReviewSubscriptionTier::Zero {
            let open_accounts_cb = callbacks.on_open_accounts.clone();
            project_card = project_card.child(
                tone_well(
                    "code-review-zero-sub-banner",
                    StatusTone::Failed,
                    lang.text("사용 가능한 구독이 없습니다", "No usable subscriptions"),
                    Some(
                        lang.text(
                            "사용 가능한 구독이 없어 리뷰어 실행을 시작할 수 없습니다.",
                            "No subscription is usable, so reviewers can't start.",
                        )
                        .to_string(),
                    ),
                    palette,
                )
                .child(
                    render_wrap_row().child(
                        chip_button(
                            "code-review-open-accounts-btn",
                            lang.text("프로바이더 계정 연결", "Connect provider account"),
                            false,
                            false,
                            palette,
                        )
                        .on_click(cx.listener(move |_, _, _, _| {
                            open_accounts_cb();
                        })),
                    ),
                ),
            );
        }

        if !status.supports_policy_config {
            project_card = project_card.child(tone_well(
                "code-review-kit-locked-banner",
                StatusTone::Needs,
                lang.text("구버전 kit에서는 계정별 확장 리뷰 정책을 저장할 수 없습니다", "An older kit can't save per-account extended review policies"),
                Some(
                    lang.text("프로젝트 kit가 afdesk/9를 지원해야 저장이 활성화됩니다. 구버전 kit에는 거짓 저장 성공을 표시하지 않습니다.", "Saving opens once the project kit supports afdesk/9. An older kit never shows a false save success.")
                        .to_string(),
                ),
                palette,
            ));
        }

        let lock_reasons = format_lock_reasons(status, lang);
        if !lock_reasons.is_empty() {
            let mut lock_box = render_sunk_section_card(palette)
                .id("code-review-lock-reasons")
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(lang.text("잠금·제약 사유", "Locks and limits")),
                );
            for reason in lock_reasons {
                lock_box = lock_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("• {reason}")),
                );
            }
            project_card = project_card.child(lock_box);
        }

        let has_conflict_err = state.policy_error.as_ref().is_some_and(|e| e.is_conflict);
        if status.stack_conflict || has_conflict_err {
            let (title, detail) = if let Some(err) =
                state.policy_error.as_ref().filter(|e| e.is_conflict)
            {
                (err.title.clone(), err.detail.clone())
            } else {
                (
                        lang.text("스택별 리뷰 정책 충돌이 감지되었습니다", "Review policies conflict between stacks").to_string(),
                        lang.text("각 스택의 현재 값을 확인한 뒤 이 판으로 전체 정책을 다시 저장해야 합니다.", "Check each stack's current values, then save the whole policy again with this version.")
                            .to_string(),
                    )
            };
            let mut conflict_box = tone_well(
                "code-review-conflict-banner",
                StatusTone::Failed,
                title,
                Some(detail),
                palette,
            );
            for sp in &status.stack_policies {
                conflict_box = conflict_box.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(lang_format!(
                            lang,
                            "스택 {}: 병렬 {} · 최대 라운드 {} · 슬롯 {}개",
                            "Stack {}: parallel {} · up to {} rounds · {} slots",
                            sp.stack,
                            if sp.policy.parallel {
                                lang.text("켜짐", "on")
                            } else {
                                lang.text("꺼짐", "off")
                            },
                            sp.policy.max_rounds,
                            sp.policy.slots.len()
                        )),
                );
            }
            let reload_keep_cb = callbacks.on_load_status.clone();
            let reload_overwrite_cb = callbacks.on_load_status.clone();
            conflict_box = conflict_box.child(
                render_wrap_row()
                    .child(
                        chip_button(
                            "code-review-reload-keep-draft-btn",
                            lang.text(
                                "최신 판 다시 불러오기 (초안 유지)",
                                "Reload latest version (keep draft)",
                            ),
                            true,
                            state.loading || state.saving,
                            palette,
                        )
                        .when(!state.loading && !state.saving, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                let cur_caps = read_caps(this);
                                if !is_capability_available(
                                    cur_caps.as_ref(),
                                    CapabilityId::AfParallelReview,
                                ) {
                                    return;
                                }
                                if let Some((pid, refresh, seq)) = access_state(this)
                                    .begin_refresh(RefreshDraftMode::RebaseRevision)
                                {
                                    reload_keep_cb(cur_caps, pid, refresh, seq);
                                }
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        chip_button(
                            "code-review-reload-conflict-btn",
                            lang.text("서버 정책으로 덮어쓰기", "Overwrite with server policy"),
                            false,
                            state.loading || state.saving,
                            palette,
                        )
                        .when(!state.loading && !state.saving, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                let cur_caps = read_caps(this);
                                if !is_capability_available(
                                    cur_caps.as_ref(),
                                    CapabilityId::AfParallelReview,
                                ) {
                                    return;
                                }
                                if let Some((pid, refresh, seq)) =
                                    access_state(this).begin_refresh(RefreshDraftMode::ClearDraft)
                                {
                                    reload_overwrite_cb(cur_caps, pid, refresh, seq);
                                }
                                cx.notify();
                            }))
                        }),
                    ),
            );
            project_card = project_card.child(conflict_box);
        }

        if let Some(err) = state.policy_error.as_ref().filter(|e| !e.is_conflict) {
            project_card = project_card.child(tone_well(
                "code-review-error-banner",
                StatusTone::Failed,
                err.title.clone(),
                Some(err.detail.clone()),
                palette,
            ));
        }

        if let Some(ok_msg) = &state.save_success_msg {
            project_card = project_card.child(tone_well(
                "code-review-save-success",
                StatusTone::Done,
                ok_msg.clone(),
                None,
                palette,
            ));
        }
    }

    root = root.child(project_card);

    let (Some(status), Some(draft)) = (state.status.as_ref(), state.active_draft()) else {
        return root.into_any_element();
    };

    let supports_policy = status.supports_policy_config;
    let policy_editable = state.can_edit_policy();
    let runner_cap = status.resolved_runner_max_parallel_cap();
    let min_rounds = status.resolved_min_rounds();
    let max_rounds = status.resolved_max_rounds();

    let parallel_help = if !supports_policy {
        lang.text(
            "afdesk/9 지원 kit에서만 전환할 수 있습니다.",
            "You can only switch this with a kit that supports afdesk/9.",
        )
        .to_string()
    } else if status.usable_count == 0 {
        lang.text(
            "사용 가능한 구독이 1개 이상일 때 선택할 수 있습니다.",
            "You can choose this with at least 1 usable subscription.",
        )
        .to_string()
    } else if draft.slots.len() <= 1 {
        lang.text(
            "병렬을 켜도 슬롯이 1개면 실제 동시성은 1입니다.",
            "With one slot, reviews run one at a time even when parallel is on.",
        )
        .to_string()
    } else {
        lang_format!(
            lang,
            "켜면 슬롯 수({})와 실행기 상한({runner_cap}) 중 작은 값으로 동시 실행합니다.",
            "When on, it runs as many at once as the smaller of the slots ({}) and the launcher limit ({runner_cap}).",
            draft.slots.len()
        )
    };

    let parallel_disabled = !policy_editable || status.usable_count == 0;
    let parallel_row = render_wrap_row_between()
        .child(
            render_fill_column_wide()
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("병렬 리뷰 실행", "Run reviews in parallel")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(parallel_help),
                ),
        )
        .child(
            wrap_row_fit()
                .child(
                    chip_button(
                        "code-review-parallel-on",
                        lang.text("병렬 켜짐", "Parallel"),
                        draft.parallel,
                        parallel_disabled,
                        palette,
                    )
                    .when(!parallel_disabled, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            access_state(this).set_parallel(true);
                            cx.notify();
                        }))
                    }),
                )
                .child(
                    chip_button(
                        "code-review-parallel-off",
                        lang.text("순차 (꺼짐)", "Sequential (off)"),
                        !draft.parallel,
                        parallel_disabled,
                        palette,
                    )
                    .when(!parallel_disabled, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            access_state(this).set_parallel(false);
                            cx.notify();
                        }))
                    }),
                ),
        );

    let mut round_pills = wrap_row_fit();
    for round in min_rounds..=max_rounds {
        round_pills = round_pills.child(
            chip_button(
                format!("code-review-max-rounds-{round}"),
                lang_format!(lang, "{round}라운드", "{round} rounds"),
                draft.max_rounds == round,
                !policy_editable,
                palette,
            )
            .when(policy_editable, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    access_state(this).set_max_rounds(round);
                    cx.notify();
                }))
            }),
        );
    }

    let rounds_row = render_wrap_row_between()
        .child(
            render_fill_column_wide()
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("최대 리뷰 라운드", "Maximum review rounds")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang_format!(lang,
                            "리뷰어 슬롯 수({}개)와 독립된 상한({min_rounds}~{max_rounds}라운드)입니다.", "This limit ({min_rounds}–{max_rounds} rounds) is separate from the number of reviewer slots ({}).",
                            draft.slots.len()
                        )),
                ),
        )
        .child(round_pills);

    let is_single_floor = status.floor == ReviewFloor::Single.as_str();
    let floor_disabled = state.saving || state.loading || !status.supports_review_config;
    let floor_row = render_wrap_row_between()
        .child(
            render_fill_column_wide()
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("독립 승인 정족수 하한", "Independent approval quorum minimum")),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(if is_single_floor {
                            lang.text("현재 단일 승인(1) 하한입니다. 교차 제공자 정족수(2)로 복구할 수 있습니다.", "The minimum is now a single approval (1). You can restore the cross-provider quorum (2).")
                        } else {
                            lang.text("현재 교차 제공자 정족수(2) 하한입니다. 같은 제공자 계정 중복 승인은 1건으로만 집계됩니다.", "The minimum is now a cross-provider quorum (2). Approvals from accounts of the same provider count as 1.")
                        }),
                ),
        )
        .child(
            chip_button(
                "code-review-floor-toggle-btn",
                if is_single_floor {
                    lang.text("교차 제공자(2)로 복구", "Restore cross-provider (2)")
                } else {
                    lang.text("단일(1) 하한으로 낮추기", "Lower minimum to single (1)")
                },
                is_single_floor,
                floor_disabled,
                palette,
            )
            .when(!floor_disabled, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    access_state(this).request_floor_toggle();
                    cx.notify();
                }))
            }),
        );

    let mut execution_card = section_card(
        lang.text("실행 방식 및 라운드·정족수", "Run mode, rounds, and quorum"),
        lang.text("병렬 여부와 최대 라운드(1~3)는 리뷰어 슬롯 수와 별도로 설정합니다.", "Parallel mode and the maximum rounds (1–3) are set separately from the number of reviewer slots."),
        palette,
    )
    .id("code-review-execution-section")
    .child(parallel_row)
    .child(rounds_row)
    .child(floor_row);

    if let Some(target_floor) = state.pending_floor_confirm {
        let floor_cb = callbacks.on_set_floor.clone();
        let (title, detail) = match target_floor {
            ReviewFloor::Single => (
                lang.text("독립 승인 하한을 단일(1)로 낮출까요?", "Lower the independent approval minimum to single (1)?"),
                lang.text("단일 하한은 이 프로젝트의 모든 워크플로에 적용되며 1개 제공자 승인만으로 통과 기준이 낮아집니다.", "A single minimum applies to every workflow in this project and lets one provider's approval pass."),
            ),
            ReviewFloor::CrossProvider => (
                lang.text("독립 승인 하한을 교차 제공자(2)로 복구할까요?", "Restore the independent approval minimum to cross-provider (2)?"),
                lang.text("교차 제공자 하한은 서로 다른 제공자의 독립 승인 2건을 요구합니다.", "The cross-provider minimum needs 2 independent approvals from different providers."),
            ),
        };
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let confirm_btn = div()
            .id("code-review-floor-confirm-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S3U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(if target_floor == ReviewFloor::Single {
                danger_bg
            } else {
                primary_action_style(palette, true).0
            })
            .border_1()
            .border_color(if target_floor == ReviewFloor::Single {
                danger_border
            } else {
                rgba(palette.line2)
            })
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if target_floor == ReviewFloor::Single {
                danger_fg
            } else {
                primary_action_style(palette, true).1
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let cur_caps = read_caps(this);
                if !is_capability_available(cur_caps.as_ref(), CapabilityId::AfParallelReview) {
                    return;
                }
                if let Some((req, seq)) = access_state(this).begin_confirm_floor() {
                    floor_cb(cur_caps, req, seq);
                }
                cx.notify();
            }))
            .child(lang.text("확인", "Confirm"));

        execution_card = execution_card.child(
            tone_well(
                "code-review-floor-confirm-box",
                if target_floor == ReviewFloor::Single {
                    StatusTone::Needs
                } else {
                    StatusTone::Idle
                },
                title,
                Some(detail.to_string()),
                palette,
            )
            .child(
                render_wrap_row().child(confirm_btn).child(
                    chip_button(
                        "code-review-floor-cancel-btn",
                        lang.text("취소", "Cancel"),
                        false,
                        state.saving,
                        palette,
                    )
                    .when(!state.saving, |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            access_state(this).cancel_floor_confirm();
                            cx.notify();
                        }))
                    }),
                ),
            ),
        );
    }

    root = root.child(execution_card);

    let active_run_reviews: Vec<&AfBoardRunReview> = inputs
        .af_state
        .map(|af| {
            af.runs
                .iter()
                .filter(|run| {
                    active_project_id.is_empty()
                        || run.project.as_deref() == Some(active_project_id.as_str())
                })
                .filter_map(|run| run.review.as_ref())
                .collect()
        })
        .unwrap_or_default();
    let project_held = inputs.af_state.is_some_and(|af| {
        af.hold.is_some()
            || af
                .projects
                .iter()
                .any(|p| p.id == active_project_id && p.hold.is_some())
    });

    let mut lifecycle_card = section_card(
        lang.text("구독·계정별 한도 및 실행 상태", "Limits and run state by subscription and account"),
        lang.text("5시간·주간 한도, 취소, 권한 상실, 대체 중, 보류, 재인증, 재개 상태를 서버 기준 그대로 구분해 표시합니다.", "Shows 5-hour and weekly limits, cancellations, lost access, backups, holds, sign-ins, and resumes exactly as the server reports them."),
        palette,
    )
    .id("code-review-lifecycle-section");

    for unit in &status.units {
        let badges = classify_unit_lifecycle_badges(
            unit,
            &state.accounts,
            &state.rate_windows,
            project_held,
            &active_run_reviews,
            lang,
        );
        let account_opts = get_unit_account_options(Some(unit), &state.accounts);
        let accounts_text = if account_opts.is_empty() {
            lang.text("허용된 계정 없음", "No allowed account")
                .to_string()
        } else {
            lang_format!(
                lang,
                "계정 {}",
                "Account {}",
                account_opts
                    .iter()
                    .map(|a| a.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let mut badge_row = wrap_row_fit();
        for badge in &badges {
            badge_row = badge_row.child(status_pill(
                palette,
                badge_glyph(badge.tone),
                badge.label.clone(),
                badge.tone,
            ));
        }
        let mut unit_box = render_sunk_section_card(palette).w_full().min_w_0().child(
            render_wrap_row_between()
                .child(
                    wrap_row_fit()
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(unit.provider.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(accounts_text),
                        ),
                )
                .child(badge_row),
        );
        if let Some(raw_reason) = unit
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            unit_box = unit_box.child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "서버 사유: {raw_reason}",
                        "Server reason: {raw_reason}"
                    )),
            );
        }
        for badge in badges {
            if let Some(detail) = badge.detail {
                unit_box = unit_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("{}: {detail}", badge.label)),
                );
            }
        }
        lifecycle_card = lifecycle_card.child(unit_box);
    }

    root = root.child(lifecycle_card);

    let mut slots_card = section_card(
        lang.text("리뷰어 슬롯 및 명시적 대체 순서", "Reviewer slots and backup order"),
        lang.text("각 슬롯의 주 후보(제공자·계정·모델·추론 강도)와 소진·권한 상실 시 사용할 명시적 대체 후보 순서를 지정합니다.", "Set each slot's primary reviewer (provider, account, model, reasoning effort) and the backup order to use when limits run out or access is lost."),
        palette,
    )
    .id("code-review-slots-section");

    let add_slot_disabled = !policy_editable || status.units.is_empty();
    slots_card = slots_card.child(
        render_wrap_row_between()
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(lang,
                        "구성된 슬롯 {}개 · 자동 계정 순환 금지(명시된 대체 순서만 사용)", "{} slots set · accounts never rotate automatically (only the backup order you set is used)",
                        draft.slots.len()
                    )),
            )
            .child(
                chip_button(
                    "code-review-slot-add-btn",
                    lang.text("+ 리뷰어 슬롯 추가", "+ Add reviewer slot"),
                    false,
                    add_slot_disabled,
                    palette,
                )
                .when(!add_slot_disabled, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        access_state(this).add_slot();
                        cx.notify();
                    }))
                }),
            ),
    );

    let slot_count = draft.slots.len();
    for (slot_idx, slot) in draft.slots.iter().enumerate() {
        let primary_unit = find_unit(status, &slot.primary.provider);
        let primary_accounts = get_unit_account_options(primary_unit, &state.accounts);
        let primary_models = get_models_for_provider(status, &slot.primary.provider);
        let primary_efforts = get_efforts_for_model(
            status,
            &slot.primary.provider,
            slot.primary.model.as_deref(),
            allow_effort_max,
        );
        let account_label = primary_accounts
            .iter()
            .find(|a| a.id == slot.primary.account_id)
            .map(|a| a.label.clone())
            .or_else(|| {
                (!slot.primary.account_id.is_empty()).then(|| slot.primary.account_id.clone())
            })
            .unwrap_or_else(|| {
                lang.text("허용된 계정 없음", "No allowed account")
                    .to_string()
            });
        let model_label = slot
            .primary
            .model
            .as_deref()
            .map(|mid| {
                primary_models
                    .iter()
                    .find(|m| m.id == mid)
                    .and_then(|m| m.label.as_deref())
                    .unwrap_or(mid)
                    .to_string()
            })
            .unwrap_or_else(|| lang.text("기본 모델", "Default model").to_string());
        let effort_label = slot
            .primary
            .effort
            .clone()
            .unwrap_or_else(|| lang.text("기본 강도", "Default effort").to_string());

        let remove_disabled = !policy_editable || slot_count <= 1;
        let account_disabled =
            !policy_editable || (primary_accounts.is_empty() && slot.primary.account_id.is_empty());
        let model_disabled =
            !policy_editable || (primary_models.is_empty() && slot.primary.model.is_none());
        let effort_disabled =
            !policy_editable || (primary_efforts.is_empty() && slot.primary.effort.is_none());

        let mut slot_box = render_sunk_section_card(palette)
            .id(SharedString::from(format!("code-review-slot-{}", slot.id)))
            .w_full()
            .min_w_0()
            .child(
                render_wrap_row_between()
                    .child(
                        wrap_row_fit()
                            .child(status_pill(palette, "•", slot.id.clone(), StatusTone::Idle))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text("주 리뷰어", "Primary reviewer")),
                            ),
                    )
                    .child(
                        chip_button(
                            format!("code-review-slot-remove-{slot_idx}"),
                            lang.text("제거", "Remove"),
                            false,
                            remove_disabled,
                            palette,
                        )
                        .when(!remove_disabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                access_state(this).remove_slot(slot_idx);
                                cx.notify();
                            }))
                        }),
                    ),
            )
            .child(
                render_wrap_row_tight()
                    .child(
                        chip_button(
                            format!("code-review-slot-{slot_idx}-provider"),
                            lang_format!(lang, "제공자: {}", "Provider: {}", slot.primary.provider),
                            false,
                            !policy_editable || status.units.len() <= 1,
                            palette,
                        )
                        .when(
                            policy_editable && status.units.len() > 1,
                            |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    access_state(this).cycle_slot_primary_provider(slot_idx);
                                    cx.notify();
                                }))
                            },
                        ),
                    )
                    .child(
                        chip_button(
                            format!("code-review-slot-{slot_idx}-account"),
                            lang_format!(lang, "계정: {account_label}", "Account: {account_label}"),
                            false,
                            account_disabled,
                            palette,
                        )
                        .when(!account_disabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                access_state(this).cycle_slot_primary_account(slot_idx);
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        chip_button(
                            format!("code-review-slot-{slot_idx}-model"),
                            lang_format!(lang, "모델: {model_label}", "Model: {model_label}"),
                            false,
                            model_disabled,
                            palette,
                        )
                        .when(!model_disabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                access_state(this).cycle_slot_primary_model(slot_idx);
                                cx.notify();
                            }))
                        }),
                    )
                    .child(
                        chip_button(
                            format!("code-review-slot-{slot_idx}-effort"),
                            lang_format!(
                                lang,
                                "추론 강도: {effort_label}",
                                "Reasoning effort: {effort_label}"
                            ),
                            false,
                            effort_disabled,
                            palette,
                        )
                        .when(!effort_disabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                access_state(this)
                                    .cycle_slot_primary_effort(slot_idx, allow_effort_max);
                                cx.notify();
                            }))
                        }),
                    ),
            );

        let backup_add_disabled = !policy_editable || status.units.is_empty();
        let mut backups_section = div()
            .w_full()
            .pt(px(space::S2U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                render_wrap_row_between()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .child(lang_format!(
                                lang,
                                "대체 후보 순서 ({}개)",
                                "Backup order ({})",
                                slot.backups.len()
                            )),
                    )
                    .child(
                        chip_button(
                            format!("code-review-slot-{slot_idx}-backup-add"),
                            lang.text("+ 대체 후보 추가", "+ Add backup"),
                            false,
                            backup_add_disabled,
                            palette,
                        )
                        .when(!backup_add_disabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                access_state(this).add_backup(slot_idx);
                                cx.notify();
                            }))
                        }),
                    ),
            );

        let backup_len = slot.backups.len();
        for (backup_idx, backup) in slot.backups.iter().enumerate() {
            let b_unit = find_unit(status, &backup.provider);
            let b_accounts = get_unit_account_options(b_unit, &state.accounts);
            let b_models = get_models_for_provider(status, &backup.provider);
            let b_efforts = get_efforts_for_model(
                status,
                &backup.provider,
                backup.model.as_deref(),
                allow_effort_max,
            );
            let b_acc_label = b_accounts
                .iter()
                .find(|a| a.id == backup.account_id)
                .map(|a| a.label.clone())
                .or_else(|| (!backup.account_id.is_empty()).then(|| backup.account_id.clone()))
                .unwrap_or_else(|| {
                    lang.text("허용된 계정 없음", "No allowed account")
                        .to_string()
                });
            let b_model_label = backup
                .model
                .as_deref()
                .map(|mid| {
                    b_models
                        .iter()
                        .find(|m| m.id == mid)
                        .and_then(|m| m.label.as_deref())
                        .unwrap_or(mid)
                        .to_string()
                })
                .unwrap_or_else(|| lang.text("기본 모델", "Default model").to_string());
            let b_effort_label = backup
                .effort
                .clone()
                .unwrap_or_else(|| lang.text("기본 강도", "Default effort").to_string());

            let up_disabled = !policy_editable || backup_idx == 0;
            let down_disabled = !policy_editable || backup_idx + 1 >= backup_len;
            let b_acc_disabled =
                !policy_editable || (b_accounts.is_empty() && backup.account_id.is_empty());
            let b_model_disabled =
                !policy_editable || (b_models.is_empty() && backup.model.is_none());
            let b_effort_disabled =
                !policy_editable || (b_efforts.is_empty() && backup.effort.is_none());

            let backup_row = div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    render_wrap_row_between()
                        .child(status_pill(
                            palette,
                            "#",
                            format!("{}", backup_idx + 1),
                            StatusTone::Idle,
                        ))
                        .child(
                            wrap_row_fit()
                                .child(
                                    chip_button(
                                        format!("code-review-backup-{slot_idx}-{backup_idx}-up"),
                                        "↑",
                                        false,
                                        up_disabled,
                                        palette,
                                    )
                                    .when(!up_disabled, |el| {
                                        el.on_click(cx.listener(move |this, _, _, cx| {
                                            access_state(this)
                                                .move_backup(slot_idx, backup_idx, true);
                                            cx.notify();
                                        }))
                                    }),
                                )
                                .child(
                                    chip_button(
                                        format!("code-review-backup-{slot_idx}-{backup_idx}-down"),
                                        "↓",
                                        false,
                                        down_disabled,
                                        palette,
                                    )
                                    .when(
                                        !down_disabled,
                                        |el| {
                                            el.on_click(cx.listener(move |this, _, _, cx| {
                                                access_state(this)
                                                    .move_backup(slot_idx, backup_idx, false);
                                                cx.notify();
                                            }))
                                        },
                                    ),
                                )
                                .child(
                                    chip_button(
                                        format!(
                                            "code-review-backup-{slot_idx}-{backup_idx}-remove"
                                        ),
                                        lang.text("삭제", "Delete"),
                                        false,
                                        !policy_editable,
                                        palette,
                                    )
                                    .when(
                                        policy_editable,
                                        |el| {
                                            el.on_click(cx.listener(move |this, _, _, cx| {
                                                access_state(this)
                                                    .remove_backup(slot_idx, backup_idx);
                                                cx.notify();
                                            }))
                                        },
                                    ),
                                ),
                        ),
                )
                .child(
                    render_wrap_row_tight()
                        .child(
                            chip_button(
                                format!("code-review-backup-{slot_idx}-{backup_idx}-provider"),
                                lang_format!(lang, "제공자: {}", "Provider: {}", backup.provider),
                                false,
                                !policy_editable || status.units.len() <= 1,
                                palette,
                            )
                            .when(
                                policy_editable && status.units.len() > 1,
                                |el| {
                                    el.on_click(cx.listener(move |this, _, _, cx| {
                                        access_state(this)
                                            .cycle_backup_provider(slot_idx, backup_idx);
                                        cx.notify();
                                    }))
                                },
                            ),
                        )
                        .child(
                            chip_button(
                                format!("code-review-backup-{slot_idx}-{backup_idx}-account"),
                                lang_format!(lang, "계정: {b_acc_label}", "Account: {b_acc_label}"),
                                false,
                                b_acc_disabled,
                                palette,
                            )
                            .when(!b_acc_disabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    access_state(this).cycle_backup_account(slot_idx, backup_idx);
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            chip_button(
                                format!("code-review-backup-{slot_idx}-{backup_idx}-model"),
                                lang_format!(
                                    lang,
                                    "모델: {b_model_label}",
                                    "Model: {b_model_label}"
                                ),
                                false,
                                b_model_disabled,
                                palette,
                            )
                            .when(!b_model_disabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    access_state(this).cycle_backup_model(slot_idx, backup_idx);
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            chip_button(
                                format!("code-review-backup-{slot_idx}-{backup_idx}-effort"),
                                lang_format!(
                                    lang,
                                    "추론 강도: {b_effort_label}",
                                    "Reasoning effort: {b_effort_label}"
                                ),
                                false,
                                b_effort_disabled,
                                palette,
                            )
                            .when(!b_effort_disabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    access_state(this).cycle_backup_effort(
                                        slot_idx,
                                        backup_idx,
                                        allow_effort_max,
                                    );
                                    cx.notify();
                                }))
                            }),
                        ),
                );
            backups_section = backups_section.child(backup_row);
        }

        slot_box = slot_box.child(backups_section);
        slots_card = slots_card.child(slot_box);
    }

    let blockers = state.account_blockers();
    if !blockers.is_empty() {
        slots_card = slots_card.child(tone_well(
            "code-review-account-blocked-banner",
            StatusTone::Needs,
            lang.text(
                "허용된 계정이 없는 프로바이더가 포함되어 있어 저장할 수 없습니다",
                "It can't be saved because a provider has no allowed account",
            ),
            Some(blockers.join(", ")),
            palette,
        ));
    }

    let dirty = state.is_dirty();
    let can_save = state.can_save();
    let save_cb = callbacks.on_save_policy.clone();
    slots_card = slots_card.child(
        div()
            .w_full()
            .pt(px(space::S2_5U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(space::S2U))
            .child(
                chip_button(
                    "code-review-reset-btn",
                    lang.text("변경 취소", "Discard changes"),
                    false,
                    !dirty || state.saving,
                    palette,
                )
                .when(dirty && !state.saving, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        access_state(this).reset_draft();
                        cx.notify();
                    }))
                }),
            )
            .child(
                primary_button(
                    "code-review-save-btn",
                    if state.saving {
                        lang.text("저장 중...", "Saving…")
                    } else {
                        lang.text("정책 저장", "Save policy")
                    },
                    can_save,
                    palette,
                )
                .when(can_save, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        let cur_caps = read_caps(this);
                        if !is_capability_available(
                            cur_caps.as_ref(),
                            CapabilityId::AfParallelReview,
                        ) {
                            return;
                        }
                        if let Some((req, seq)) = access_state(this).begin_save_policy() {
                            save_cb(cur_caps, req, seq);
                        }
                        cx.notify();
                    }))
                }),
            ),
    );

    root = root.child(slots_card);
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{
        AccountQuotaSnapshot, AfBoardRunReviewSlot, AfReviewDeclaredConfig, AfReviewDeclaredSlot,
        HostCompatibility, ProfileIsolation, ProviderAccount, ProviderAccountAuthMode,
        ProviderAccountStatus, StackReviewPolicySnapshot,
    };

    fn sample_account(
        id: &str,
        provider: &str,
        label: &str,
        auth_state: AccountAuthState,
        enabled: bool,
        archived: bool,
    ) -> ProviderAccountWithStatus {
        ProviderAccountWithStatus {
            account: ProviderAccount {
                id: id.to_string(),
                provider_kind: provider.to_string(),
                label: label.to_string(),
                default_display_number: None,
                display_alias: None,
                auth_generation: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::HostDefault,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled,
                priority: 1,
                default_model: None,
                default_effort: None,
                created_at: "2026-12-01T00:00:00Z".to_string(),
                updated_at: "2026-12-01T00:00:00Z".to_string(),
                archived_at: archived.then(|| "2026-12-10T00:00:00Z".to_string()),
            },
            status: ProviderAccountStatus {
                account_id: id.to_string(),
                auth_state,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot::default(),
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalAndCloud,
                error_message: None,
                verification_state: None,
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: None,
                failure_class: None,
                usage: None,
            },
        }
    }

    fn sample_v9_status() -> AfReviewStatusResponse {
        let mut available_models = HashMap::new();
        available_models.insert(
            "claude".to_string(),
            vec![
                AfReviewModelOption {
                    id: "claude-opus-5-5".to_string(),
                    label: Some("Opus 5.5".to_string()),
                    efforts: vec![
                        "low".to_string(),
                        "medium".to_string(),
                        "high".to_string(),
                        "max".to_string(),
                    ],
                    default_effort: Some("high".to_string()),
                },
                AfReviewModelOption {
                    id: "claude-sonnet-4-6".to_string(),
                    label: Some("Sonnet 4.6".to_string()),
                    efforts: vec!["medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                },
            ],
        );
        available_models.insert(
            "codex".to_string(),
            vec![AfReviewModelOption {
                id: "gpt-6-3-astra".to_string(),
                label: Some("GPT 6.3".to_string()),
                efforts: vec!["medium".to_string(), "high".to_string()],
                default_effort: Some("high".to_string()),
            }],
        );
        let mut supports_effort = HashMap::new();
        supports_effort.insert("claude".to_string(), true);
        supports_effort.insert("codex".to_string(), true);
        AfReviewStatusResponse {
            project_id: "proj-961".to_string(),
            supports_review_config: true,
            supports_policy_config: true,
            degraded_reason: None,
            kit_capabilities: vec!["afdesk/6".to_string(), "afdesk/9".to_string()],
            profile: Some("default".to_string()),
            backend: Some("sandbox".to_string()),
            floor: "cross_provider".to_string(),
            required: 2,
            usable_count: 2,
            legacy_max_slot_cap: Some(2),
            runner_max_parallel_cap: Some(3),
            max_parallel_cap: 3,
            recommended_max_parallel: 2,
            effective_max_parallel: Some(1),
            independent_provider_count: Some(1),
            min_rounds_cap: Some(1),
            max_rounds_cap: Some(3),
            drift: "none".to_string(),
            revision: Some("rev-1".to_string()),
            policy: Some(ReviewPolicy {
                revision: Some("rev-1".to_string()),
                parallel: true,
                max_rounds: 3,
                slots: vec![ReviewSlot {
                    id: "slot-1".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-c1".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: vec![],
                }],
            }),
            has_extended_policy: true,
            policy_parse_error: None,
            stack_policies: vec![],
            stack_conflict: false,
            declared: AfReviewDeclaredConfig {
                slots: vec![AfReviewDeclaredSlot {
                    provider: "claude".to_string(),
                    model: Some("claude-opus-5-5".to_string()),
                    effort: Some("high".to_string()),
                }],
                max_parallel: 1,
            },
            units: vec![
                AfReviewUnit {
                    provider: "claude".to_string(),
                    pinned: true,
                    version: Some("2.1.300".to_string()),
                    launcher: Some("/usr/local/bin/claude".to_string()),
                    credential: "oauth".to_string(),
                    logged_in: Some(true),
                    login_expires_at: None,
                    disabled: false,
                    usable: true,
                    reason: None,
                    supports_effort: true,
                    account_count: 2,
                    account_labels: vec!["Work".to_string(), "Personal".to_string()],
                    account_ids: Some(vec!["acc-c1".to_string(), "acc-c2".to_string()]),
                },
                AfReviewUnit {
                    provider: "codex".to_string(),
                    pinned: true,
                    version: Some("0.160.0".to_string()),
                    launcher: Some("/usr/local/bin/codex".to_string()),
                    credential: "oauth".to_string(),
                    logged_in: Some(true),
                    login_expires_at: None,
                    disabled: false,
                    usable: true,
                    reason: None,
                    supports_effort: true,
                    account_count: 1,
                    account_labels: vec!["CodexMain".to_string()],
                    account_ids: Some(vec!["acc-x1".to_string()]),
                },
            ],
            available_models,
            supports_effort,
            checked_at: "2026-12-16T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn draft_mutations_rounds_slots_backups_and_payload() {
        let status = sample_v9_status();
        let accounts = vec![
            sample_account(
                "acc-c1",
                "claude",
                "Work",
                AccountAuthState::Ready,
                true,
                false,
            ),
            sample_account(
                "acc-c2",
                "claude",
                "Personal",
                AccountAuthState::Ready,
                true,
                false,
            ),
            sample_account(
                "acc-x1",
                "codex",
                "CodexMain",
                AccountAuthState::Ready,
                true,
                false,
            ),
        ];
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            accounts,
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status));
        assert!(!state.is_dirty());
        assert!(!state.can_save());

        assert!(state.set_max_rounds(2));
        assert_eq!(state.active_draft().unwrap().max_rounds, 2);
        assert!(state.set_max_rounds(9));
        assert_eq!(state.active_draft().unwrap().max_rounds, 3);
        assert!(state.set_max_rounds(0));
        assert_eq!(state.active_draft().unwrap().max_rounds, 1);

        assert!(state.add_slot());
        let draft = state.active_draft().unwrap();
        assert_eq!(draft.slots.len(), 2);
        assert_eq!(draft.slots[1].primary.provider, "codex");
        assert_eq!(draft.slots[1].primary.account_id, "acc-x1");
        assert_eq!(draft.max_rounds, 1);

        assert!(state.add_backup(0));
        assert!(state.add_backup(0));
        let draft_b = state.active_draft().unwrap();
        assert_eq!(draft_b.slots[0].backups.len(), 2);
        let first_backup = draft_b.slots[0].backups[0].clone();
        let second_backup = draft_b.slots[0].backups[1].clone();
        assert!(state.move_backup(0, 1, true));
        let moved = state.active_draft().unwrap();
        assert_eq!(moved.slots[0].backups[0], second_backup);
        assert_eq!(moved.slots[0].backups[1], first_backup);

        assert!(state.remove_backup(0, 1));
        assert_eq!(state.active_draft().unwrap().slots[0].backups.len(), 1);

        assert!(state.can_save());
        let (req, _save_seq) = state.begin_save_policy().expect("save request");
        assert_eq!(req.project_id, "proj-961");
        assert_eq!(req.revision.as_deref(), Some("rev-1"));
        assert_eq!(req.policy.max_rounds, 1);
        assert_eq!(req.policy.slots.len(), 2);
        assert_eq!(req.policy.slots[0].backups.len(), 1);
    }

    #[test]
    fn conflict_reload_preserves_draft_and_rebases_revision() {
        let mut status = sample_v9_status();
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status.clone()));
        assert!(state.set_max_rounds(2));
        assert!(state.set_parallel(false));
        let (req, save_seq) = state.begin_save_policy().expect("begin save");
        assert_eq!(req.revision.as_deref(), Some("rev-1"));

        state.apply_policy_saved(
            "proj-961",
            Some(save_seq),
            Err(AfReviewApiError {
                code: Some("review_revision_conflict".to_string()),
                status: Some(409),
                message: "expected rev-1, current rev-2".to_string(),
            }),
        );
        assert!(state.policy_error.as_ref().is_some_and(|e| e.is_conflict));
        let preserved = state
            .active_draft()
            .expect("draft preserved after conflict");
        assert!(!preserved.parallel);
        assert_eq!(preserved.max_rounds, 2);

        let (_, _, rebase_seq) = state
            .begin_refresh(RefreshDraftMode::RebaseRevision)
            .expect("conflict rebase refresh");
        status.revision = Some("rev-2".to_string());
        if let Some(p) = status.policy.as_mut() {
            p.revision = Some("rev-2".to_string());
        }
        state.apply_status_result("proj-961", Some(rebase_seq), Ok(status));
        assert!(state.policy_error.is_none());
        let rebased = state
            .active_draft()
            .expect("draft still preserved after reload");
        assert_eq!(rebased.revision.as_deref(), Some("rev-2"));
        assert!(!rebased.parallel);
        assert_eq!(rebased.max_rounds, 2);

        let (retry_req, _) = state.begin_save_policy().expect("retry save with rev-2");
        assert_eq!(retry_req.revision.as_deref(), Some("rev-2"));
        assert!(!retry_req.policy.parallel);
        assert_eq!(retry_req.policy.max_rounds, 2);
    }

    #[test]
    fn non_conflict_refresh_and_floor_save_preserve_original_draft_revision() {
        let mut status = sample_v9_status();
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status.clone()));
        assert!(state.set_max_rounds(2));
        assert_eq!(
            state.active_draft().unwrap().revision.as_deref(),
            Some("rev-1")
        );

        let (_, _, refresh_seq) = state
            .begin_refresh(RefreshDraftMode::KeepRevision)
            .expect("routine refresh");
        status.revision = Some("rev-2".to_string());
        if let Some(p) = status.policy.as_mut() {
            p.revision = Some("rev-2".to_string());
        }
        state.apply_status_result("proj-961", Some(refresh_seq), Ok(status.clone()));
        assert_eq!(
            state.status.as_ref().unwrap().revision.as_deref(),
            Some("rev-2")
        );
        let draft_after_refresh = state.active_draft().expect("draft kept");
        assert_eq!(draft_after_refresh.max_rounds, 2);
        assert_eq!(draft_after_refresh.revision.as_deref(), Some("rev-1"));

        assert!(state.request_floor_toggle());
        let (_floor_req, floor_seq) = state.begin_confirm_floor().expect("floor confirm");
        let mut floor_status = status.clone();
        floor_status.floor = "single".to_string();
        floor_status.revision = Some("rev-3".to_string());
        if let Some(p) = floor_status.policy.as_mut() {
            p.revision = Some("rev-3".to_string());
        }
        state.apply_floor_saved(
            "proj-961",
            Some(floor_seq),
            Ok(AfReviewMutationResponse {
                ok: true,
                status: floor_status,
            }),
        );
        let draft_after_floor = state.active_draft().expect("draft kept after floor");
        assert_eq!(draft_after_floor.revision.as_deref(), Some("rev-1"));

        let (save_req, _) = state
            .begin_save_policy()
            .expect("save sends original rev-1");
        assert_eq!(save_req.revision.as_deref(), Some("rev-1"));
        assert_eq!(save_req.policy.revision.as_deref(), Some("rev-1"));
    }

    #[test]
    fn mutation_response_with_ok_false_is_rejected_without_clearing_draft() {
        let status = sample_v9_status();
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status.clone()));
        assert!(state.set_max_rounds(2));
        let (_req, save_seq) = state.begin_save_policy().expect("save req");

        let mut unconfirmed = status.clone();
        unconfirmed.revision = Some("rev-99".to_string());
        state.apply_policy_saved(
            "proj-961",
            Some(save_seq),
            Ok(AfReviewMutationResponse {
                ok: false,
                status: unconfirmed,
            }),
        );
        assert!(state.save_success_msg.is_none());
        assert_eq!(
            state.policy_error.as_ref().map(|e| e.code.as_str()),
            Some("mutation_refused")
        );
        assert_eq!(state.active_draft().unwrap().max_rounds, 2);
        assert_eq!(
            state.status.as_ref().unwrap().revision.as_deref(),
            Some("rev-1")
        );

        assert!(state.request_floor_toggle());
        let (_floor_req, floor_seq) = state.begin_confirm_floor().expect("floor req");
        let mut unconfirmed_floor = status;
        unconfirmed_floor.floor = "single".to_string();
        state.apply_floor_saved(
            "proj-961",
            Some(floor_seq),
            Ok(AfReviewMutationResponse {
                ok: false,
                status: unconfirmed_floor,
            }),
        );
        assert!(state.save_success_msg.is_none());
        assert_eq!(
            state.policy_error.as_ref().map(|e| e.code.as_str()),
            Some("mutation_refused")
        );
        assert_eq!(state.status.as_ref().unwrap().floor, "cross_provider");
    }

    #[test]
    fn stale_in_flight_status_load_cannot_revert_saved_status_or_consume_refresh_mode() {
        let rev1_status = sample_v9_status();
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(rev1_status.clone()));
        assert!(state.set_max_rounds(2));

        let (_, _, stale_load_seq) = state
            .begin_refresh(RefreshDraftMode::ClearDraft)
            .expect("refresh 1");
        assert!(!state.can_save());

        let (_, _, newer_load_seq) = state
            .begin_refresh(RefreshDraftMode::KeepRevision)
            .expect("refresh 2");
        state.apply_status_result("proj-961", Some(stale_load_seq), Ok(rev1_status.clone()));
        assert!(state.loading);
        assert_eq!(state.active_status_seq, Some(newer_load_seq));
        assert_eq!(state.active_draft().unwrap().max_rounds, 2);

        state.apply_status_result("proj-961", Some(newer_load_seq), Ok(rev1_status.clone()));
        assert!(!state.loading);
        assert!(state.can_save());

        let (_req, save_seq) = state.begin_save_policy().expect("save");
        let mut rev2_status = rev1_status.clone();
        rev2_status.revision = Some("rev-2".to_string());
        if let Some(p) = rev2_status.policy.as_mut() {
            p.revision = Some("rev-2".to_string());
            p.max_rounds = 2;
        }
        state.apply_policy_saved(
            "proj-961",
            Some(save_seq),
            Ok(AfReviewMutationResponse {
                ok: true,
                status: rev2_status,
            }),
        );
        assert_eq!(
            state.status.as_ref().unwrap().revision.as_deref(),
            Some("rev-2")
        );

        state.apply_status_result("proj-961", Some(stale_load_seq), Ok(rev1_status.clone()));
        state.apply_status_result("proj-961", None, Ok(rev1_status));
        assert_eq!(
            state.status.as_ref().unwrap().revision.as_deref(),
            Some("rev-2")
        );
    }

    #[test]
    fn refresh_failure_uses_refresh_error_headline() {
        let status = sample_v9_status();
        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status));
        let (_, _, seq) = state
            .begin_refresh(RefreshDraftMode::KeepRevision)
            .expect("refresh");
        state.apply_status_result(
            "proj-961",
            Some(seq),
            Err(AfReviewApiError {
                code: None,
                status: Some(503),
                message: "gateway timeout".to_string(),
            }),
        );
        let err = state.policy_error.as_ref().expect("refresh error shown");
        assert_eq!(err.title, "리뷰 상태를 다시 불러오지 못했습니다");
        assert!(err.detail.contains("gateway timeout"));
    }

    #[test]
    fn old_kit_blocks_edits_and_save_and_explicit_empty_accounts_block_save() {
        let mut old_kit = sample_v9_status();
        old_kit.supports_policy_config = false;
        old_kit.degraded_reason = Some("kit_too_old".to_string());
        old_kit.policy_parse_error = Some("unexpected field".to_string());
        old_kit.stack_conflict = true;
        old_kit.stack_policies = vec![StackReviewPolicySnapshot {
            stack: "rust".to_string(),
            profile: Some("default".to_string()),
            policy: old_kit.policy.clone().unwrap(),
        }];
        let reasons =
            format_lock_reasons(&old_kit, crate::ui_components::nara::NaraDisplayLang::Ko);
        assert!(reasons.iter().any(|r| r.contains("afdesk/9")));
        assert!(reasons.iter().any(|r| r.contains("unexpected field")));
        assert!(reasons.iter().any(|r| r.contains("kit_too_old")));

        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(old_kit));
        assert!(!state.can_edit_policy());
        assert!(!state.set_max_rounds(1));
        assert!(state.begin_save_policy().is_none());

        let mut empty_acc_status = sample_v9_status();
        empty_acc_status.units[0].account_ids = Some(vec![]);
        let mut blocked_state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        blocked_state.apply_status_result("proj-961", None, Ok(empty_acc_status));
        assert!(!blocked_state.account_blockers().is_empty());
        assert!(!blocked_state.can_save());
    }

    #[test]
    fn lifecycle_badges_distinguish_all_states_and_preserve_verbatim_unit_reason() {
        let unit = AfReviewUnit {
            provider: "claude".to_string(),
            pinned: true,
            version: Some("2.1".to_string()),
            launcher: Some("/bin/claude".to_string()),
            credential: "oauth".to_string(),
            logged_in: Some(false),
            login_expires_at: None,
            disabled: false,
            usable: false,
            reason: Some("logged_out".to_string()),
            supports_effort: true,
            account_count: 0,
            account_labels: vec![],
            account_ids: Some(vec![]),
        };
        let accounts = vec![sample_account(
            "acc-1",
            "claude",
            "Work",
            AccountAuthState::NeedsLogin,
            false,
            true,
        )];
        let windows = vec![
            RateLimitWindow {
                provider: "claude".to_string(),
                account_id: Some("acc-1".to_string()),
                account_label: Some("Work".to_string()),
                window_id: "5h_session".to_string(),
                status: "limited".to_string(),
                used_percent: Some(100.0),
                used_percent_at: None,
                resets_at: Some("2026-12-16T15:00:00Z".to_string()),
                window_minutes: None,
                observed_at: "2026-12-16T12:00:00Z".to_string(),
                label: "5h".to_string(),
                stale: false,
                ..Default::default()
            },
            RateLimitWindow {
                provider: "claude".to_string(),
                account_id: Some("acc-1".to_string()),
                account_label: Some("Work".to_string()),
                window_id: "weekly_7d".to_string(),
                status: "warning".to_string(),
                used_percent: Some(85.0),
                used_percent_at: None,
                resets_at: None,
                window_minutes: None,
                observed_at: "2026-12-16T12:00:00Z".to_string(),
                label: "7d".to_string(),
                stale: false,
                ..Default::default()
            },
        ];
        let run_review = AfBoardRunReview {
            floor: Some("cross_provider".to_string()),
            required: Some(2),
            max_parallel: Some(2),
            independence: None,
            slots: vec![AfBoardRunReviewSlot {
                reviewer: "claude".to_string(),
                model_requested: None,
                model_observed: None,
                effort: None,
                verdict: Some("failover_in_progress".to_string()),
                seq: Some(1),
            }],
        };
        let badges = classify_unit_lifecycle_badges(
            &unit,
            &accounts,
            &windows,
            true,
            &[&run_review],
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        let kinds: HashSet<ReviewLifecycleKind> = badges.iter().map(|b| b.kind).collect();
        assert!(kinds.contains(&ReviewLifecycleKind::Quota5h));
        assert!(kinds.contains(&ReviewLifecycleKind::QuotaWeekly));
        assert!(kinds.contains(&ReviewLifecycleKind::Cancelled));
        assert!(kinds.contains(&ReviewLifecycleKind::AuthLost));
        assert!(kinds.contains(&ReviewLifecycleKind::FailingOver));
        assert!(kinds.contains(&ReviewLifecycleKind::Held));
        assert!(
            badges
                .iter()
                .any(|b| b.detail.as_deref().unwrap_or("").contains("logged_out"))
        );

        let reauth_accounts = vec![sample_account(
            "acc-2",
            "codex",
            "Codex",
            AccountAuthState::Expiring,
            true,
            false,
        )];
        let codex_unit = AfReviewUnit {
            provider: "codex".to_string(),
            pinned: true,
            version: None,
            launcher: Some("/bin/codex".to_string()),
            credential: "oauth".to_string(),
            logged_in: Some(true),
            login_expires_at: None,
            disabled: false,
            usable: true,
            reason: None,
            supports_effort: true,
            account_count: 1,
            account_labels: vec!["Codex".to_string()],
            account_ids: Some(vec!["acc-2".to_string()]),
        };
        let reauth_badges = classify_unit_lifecycle_badges(
            &codex_unit,
            &reauth_accounts,
            &[],
            false,
            &[],
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(reauth_badges[0].kind, ReviewLifecycleKind::Reauth);

        let resume_badges = classify_unit_lifecycle_badges(
            &codex_unit,
            &[],
            &[],
            false,
            &[],
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(resume_badges[0].kind, ReviewLifecycleKind::Resume);

        let unpinned_unit = AfReviewUnit {
            usable: false,
            reason: Some("not_pinned".to_string()),
            ..codex_unit
        };
        let unavail_badges = classify_unit_lifecycle_badges(
            &unpinned_unit,
            &[],
            &[],
            false,
            &[],
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(unavail_badges[0].kind, ReviewLifecycleKind::Unavailable);
        assert!(
            unavail_badges[0]
                .detail
                .as_deref()
                .unwrap_or("")
                .contains("not_pinned")
        );
    }

    #[test]
    fn effort_max_gating_and_subscription_tiers_and_floor_confirmation() {
        let status = sample_v9_status();
        let efforts_no_max =
            get_efforts_for_model(&status, "claude", Some("claude-opus-5-5"), false);
        assert!(!efforts_no_max.iter().any(|e| e == "max"));
        let efforts_with_max =
            get_efforts_for_model(&status, "claude", Some("claude-opus-5-5"), true);
        assert!(efforts_with_max.iter().any(|e| e == "max"));

        assert_eq!(
            format_subscription_tier(0, crate::ui_components::nara::NaraDisplayLang::Ko).tier,
            ReviewSubscriptionTier::Zero
        );
        assert_eq!(
            format_subscription_tier(1, crate::ui_components::nara::NaraDisplayLang::Ko).tier,
            ReviewSubscriptionTier::Single
        );
        assert_eq!(
            format_subscription_tier(2, crate::ui_components::nara::NaraDisplayLang::Ko).tier,
            ReviewSubscriptionTier::Multi
        );

        let mut state = CodeReviewSettingsState {
            selected_project_id: "proj-961".to_string(),
            ..Default::default()
        };
        state.apply_status_result("proj-961", None, Ok(status));
        assert!(state.begin_confirm_floor().is_none());
        assert!(state.request_floor_toggle());
        assert_eq!(state.pending_floor_confirm, Some(ReviewFloor::Single));
        let (floor_req, _) = state.begin_confirm_floor().expect("confirmed floor req");
        assert!(floor_req.confirm);
        assert_eq!(floor_req.floor, "single");
    }

    #[test]
    fn default_provider_for_new_slot_returns_empty_when_no_units_and_picks_synthetic_provider() {
        let mut status = sample_v9_status();
        status.units.clear();
        status.policy = None;
        status.declared.slots.clear();
        status.stack_conflict = true;
        assert_eq!(default_provider_for_new_slot(&status, &[]), "");

        let draft = draft_from_review_status(&status, &[]);
        assert_eq!(draft.slots[0].primary.provider, "");
        assert!(!get_draft_account_blockers(&draft, &status, NaraDisplayLang::Ko).is_empty());
        let mut review_state = CodeReviewSettingsState {
            selected_project_id: "proj-empty-units".to_string(),
            status: Some(status.clone()),
            ..Default::default()
        };
        assert!(!review_state.can_save());

        status.units.push(AfReviewUnit {
            provider: "acme-ai".to_string(),
            usable: true,
            ..sample_v9_status().units[0].clone()
        });
        assert_eq!(default_provider_for_new_slot(&status, &[]), "acme-ai");
        review_state.status = Some(status);
        let _ = review_state.add_slot();
    }
}
