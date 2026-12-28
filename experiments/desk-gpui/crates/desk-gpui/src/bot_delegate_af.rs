use desk_protocol::{
    AfCompositionDisposition, AfCompositionItem, AfCompositionListResponse, BotDelegateAfRequest,
    DelegateAfOutcome, HostMode, RoomDelegateAfRequest,
};
use gpui::{Bounds, Pixels};

use crate::composer::ComposerBuffer;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegateAfProjectOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DelegateAfTargetKey {
    Bot(String),
    Room(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegateAfTone {
    Success,
    Warning,
    Error,
}

#[derive(Default)]
pub struct DelegateAfState {
    pub open: bool,
    pub target_key: Option<DelegateAfTargetKey>,
    pub task_input: ComposerBuffer,
    pub task_focused: bool,
    pub task_bounds: Option<Bounds<Pixels>>,
    pub task_caret_x: Option<Pixels>,
    pub task_caret_y: Option<Pixels>,
    pub projects: Vec<DelegateAfProjectOption>,
    pub chosen_project_id: Option<String>,
    pub chosen_composition: Option<String>,
    pub chosen_room_bot_id: Option<String>,
    pub compositions_project_id: Option<String>,
    pub compositions_loading: bool,
    pub compositions_error: Option<String>,
    pub compositions_request_gen: u64,
    pub compositions: Vec<AfCompositionItem>,
    pub submitting: bool,
    pub submit_gen: u64,
    pub connection_gen: u64,
    pub result: Option<DelegateAfOutcome>,
    pub result_target_key: Option<DelegateAfTargetKey>,
    pub error_message: Option<String>,
    pub error_target_key: Option<DelegateAfTargetKey>,
}

pub fn is_bot_delegate_eligible(state: &str, autonomy_level: u8) -> bool {
    state.trim().eq_ignore_ascii_case("active") && autonomy_level == 3
}

pub fn is_timeout_error_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("timed out") || lower.contains("timeout")
}

pub fn localize_delegate_error(message: &str, english: bool) -> (DelegateAfTone, String) {
    if is_timeout_error_message(message) {
        return (
            DelegateAfTone::Warning,
            if english {
                "Timed out waiting for delegation result. Check the project board before retrying to avoid duplicate runs.".to_string()
            } else {
                "실행 결과를 아직 알 수 없어요. 중복 실행 전에 프로젝트 보드를 확인해 주세요."
                    .to_string()
            },
        );
    }
    if message.trim() == "Not connected to server" {
        return (
            DelegateAfTone::Error,
            if english {
                "Not connected to server.".to_string()
            } else {
                "서버에 연결되지 않았어요.".to_string()
            },
        );
    }
    if let Some(actual) = message
        .trim()
        .strip_prefix("Unexpected composition list project:")
    {
        let actual = actual.trim();
        return (
            DelegateAfTone::Error,
            if english {
                format!("Received compositions for a different project: {actual}")
            } else {
                format!("다른 프로젝트의 작업 구성 목록을 받았어요: {actual}")
            },
        );
    }
    (
        DelegateAfTone::Error,
        if english {
            format!("Delegation failed: {message}")
        } else {
            format!("코딩 맡기기 실패: {message}")
        },
    )
}

impl DelegateAfState {
    pub fn active_buffer(&self) -> Option<&ComposerBuffer> {
        self.task_focused.then_some(&self.task_input)
    }

    pub fn active_buffer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        self.task_focused.then_some(&mut self.task_input)
    }

    pub fn clear_focus(&mut self) {
        self.task_focused = false;
        self.task_input.unmark_text();
    }

    fn reset_compositions(&mut self) {
        self.compositions.clear();
        self.compositions_project_id = None;
        self.compositions_error = None;
        self.compositions_loading = false;
        self.compositions_request_gen = self.compositions_request_gen.wrapping_add(1);
    }

    pub fn sync_projects(
        &mut self,
        projects: Vec<DelegateAfProjectOption>,
        bot_project_id: Option<&str>,
        can_load_compositions: bool,
    ) -> Option<(String, u64)> {
        self.projects = projects;
        let chosen_missing = self
            .chosen_project_id
            .as_deref()
            .is_some_and(|id| !self.projects.iter().any(|p| p.id == id));
        let comps_missing = self
            .compositions_project_id
            .as_deref()
            .is_some_and(|id| !self.projects.iter().any(|p| p.id == id));
        if chosen_missing || comps_missing {
            if chosen_missing {
                self.chosen_project_id = None;
                self.chosen_composition = None;
            }
            self.reset_compositions();
        }
        if !self.open || !can_load_compositions {
            return None;
        }
        let next_project = self.effective_project_id(bot_project_id)?;
        if self.compositions_project_id.as_deref() == Some(next_project.as_str()) {
            return None;
        }
        self.chosen_project_id = Some(next_project.clone());
        self.chosen_composition = None;
        self.reset_compositions();
        Some(self.begin_compositions_load(&next_project))
    }

    pub fn sync_connection_generation(&mut self, generation: u64) -> bool {
        if self.connection_gen == generation {
            return false;
        }
        self.connection_gen = generation;
        self.open = false;
        self.submitting = false;
        self.submit_gen = self.submit_gen.wrapping_add(1);
        self.chosen_project_id = None;
        self.chosen_composition = None;
        self.chosen_room_bot_id = None;
        self.reset_compositions();
        self.task_input.clear();
        self.result = None;
        self.result_target_key = None;
        self.error_message = None;
        self.error_target_key = None;
        self.clear_focus();
        true
    }

    pub fn on_target_switched(&mut self, next_target: Option<DelegateAfTargetKey>) {
        self.clear_focus();
        if self.target_key == next_target {
            return;
        }
        self.open = false;
        self.target_key = next_target;
        self.submitting = false;
        self.submit_gen = self.submit_gen.wrapping_add(1);
        self.chosen_project_id = None;
        self.chosen_composition = None;
        self.chosen_room_bot_id = None;
        self.reset_compositions();
        self.task_input.clear();
        self.result = None;
        self.result_target_key = None;
        self.error_message = None;
        self.error_target_key = None;
    }

    pub fn effective_project_id(&self, bot_project_id: Option<&str>) -> Option<String> {
        if let Some(chosen) = self.chosen_project_id.as_deref()
            && self.projects.iter().any(|p| p.id == chosen)
        {
            return Some(chosen.to_string());
        }
        if let Some(bound) = bot_project_id.map(str::trim).filter(|s| !s.is_empty())
            && self.projects.iter().any(|p| p.id == bound)
        {
            return Some(bound.to_string());
        }
        self.projects.first().map(|p| p.id.clone())
    }

    pub fn toggle_open(
        &mut self,
        target: DelegateAfTargetKey,
        bot_project_id: Option<&str>,
        can_load_compositions: bool,
    ) -> Option<(String, u64)> {
        let same_target = self.target_key.as_ref() == Some(&target);
        if self.open && same_target {
            self.open = false;
            self.clear_focus();
            return None;
        }
        if !same_target {
            self.on_target_switched(Some(target));
        }
        self.open = true;
        let next_project = self.effective_project_id(bot_project_id);
        let project_changed = self.chosen_project_id != next_project;
        self.chosen_project_id = next_project;
        if project_changed {
            self.chosen_composition = None;
            self.reset_compositions();
        }
        let project_id = self.chosen_project_id.clone()?;
        let already_loaded = self.compositions_project_id.as_deref() == Some(project_id.as_str())
            && !self.compositions_loading
            && self.compositions_error.is_none();
        if already_loaded || !can_load_compositions {
            return None;
        }
        Some(self.begin_compositions_load(&project_id))
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_focus();
    }

    pub fn select_project(
        &mut self,
        project_id: String,
        can_load_compositions: bool,
    ) -> Option<(String, u64)> {
        if !self.projects.iter().any(|p| p.id == project_id) {
            return None;
        }
        let same_project = self.chosen_project_id.as_deref() == Some(project_id.as_str());
        let already_loaded = self.compositions_project_id.as_deref() == Some(project_id.as_str())
            && !self.compositions_loading
            && self.compositions_error.is_none();
        if same_project && already_loaded {
            return None;
        }
        self.chosen_project_id = Some(project_id.clone());
        self.chosen_composition = None;
        self.reset_compositions();
        if !can_load_compositions {
            return None;
        }
        Some(self.begin_compositions_load(&project_id))
    }

    pub fn begin_compositions_load(&mut self, project_id: &str) -> (String, u64) {
        self.compositions_request_gen = self.compositions_request_gen.wrapping_add(1);
        self.compositions_project_id = Some(project_id.to_string());
        self.compositions_loading = true;
        self.compositions_error = None;
        (project_id.to_string(), self.compositions_request_gen)
    }

    pub fn apply_compositions_result(
        &mut self,
        connection_gen: u64,
        request_gen: u64,
        project_id: &str,
        result: Result<AfCompositionListResponse, String>,
    ) -> bool {
        if self.connection_gen != connection_gen
            || self.compositions_request_gen != request_gen
            || self.compositions_project_id.as_deref() != Some(project_id)
        {
            return false;
        }
        self.compositions_loading = false;
        match result {
            Ok(list) => {
                if list.project != project_id {
                    self.compositions.clear();
                    self.chosen_composition = None;
                    self.compositions_error = Some(format!(
                        "Unexpected composition list project: {}",
                        list.project
                    ));
                    return true;
                }
                let supports_custom = list.kit.supports_custom_workflows;
                let supports_custom_report = list.kit.supports_custom_report_workflows;
                let customs = list.customs.into_iter().filter(|item| {
                    supports_custom
                        && (item.disposition != Some(AfCompositionDisposition::Report)
                            || supports_custom_report)
                });
                let mut choices: Vec<AfCompositionItem> = list
                    .builtins
                    .into_iter()
                    .chain(customs)
                    .filter(|item| item.valid)
                    .collect();
                if let Some(selected) = self.chosen_composition.as_deref()
                    && !choices
                        .iter()
                        .any(|item| item.selector == selected && item.is_selectable())
                {
                    self.chosen_composition = None;
                }
                choices.shrink_to_fit();
                self.compositions = choices;
                self.compositions_error = None;
            }
            Err(err) => {
                self.compositions.clear();
                self.chosen_composition = None;
                self.compositions_error = Some(err);
            }
        }
        true
    }

    pub fn select_composition(&mut self, selector: Option<String>) {
        match selector {
            None => self.chosen_composition = None,
            Some(sel) => {
                if self
                    .compositions
                    .iter()
                    .any(|item| item.selector == sel && item.is_selectable())
                {
                    self.chosen_composition = Some(sel);
                }
            }
        }
    }

    pub fn select_room_bot(&mut self, bot_id: Option<String>, eligible_member_ids: &[String]) {
        match bot_id {
            None => self.chosen_room_bot_id = None,
            Some(id) if eligible_member_ids.iter().any(|m| m == &id) => {
                self.chosen_room_bot_id = Some(id);
            }
            Some(_) => {}
        }
    }

    pub fn prune_room_bot_selection(&mut self, eligible_member_ids: &[String]) {
        if let Some(selected) = self.chosen_room_bot_id.as_deref()
            && !eligible_member_ids.iter().any(|m| m == selected)
        {
            self.chosen_room_bot_id = None;
        }
    }

    pub fn effective_room_bot_id(&self, eligible_member_ids: &[String]) -> Option<String> {
        self.chosen_room_bot_id
            .as_deref()
            .filter(|id| eligible_member_ids.iter().any(|m| m.as_str() == *id))
            .map(ToOwned::to_owned)
    }

    pub fn can_submit(&self, disabled: bool, effective_project_id: Option<&str>) -> bool {
        !disabled
            && !self.submitting
            && !self.task_input.text().trim().is_empty()
            && !self.task_input.is_composing()
            && effective_project_id.is_some_and(|p| !p.trim().is_empty())
    }

    pub fn begin_submit(&mut self, target_key: DelegateAfTargetKey) -> (u64, u64) {
        self.submit_gen = self.submit_gen.wrapping_add(1);
        self.submitting = true;
        self.target_key = Some(target_key);
        self.result = None;
        self.result_target_key = None;
        self.error_message = None;
        self.error_target_key = None;
        (self.connection_gen, self.submit_gen)
    }

    pub fn apply_submit_result(
        &mut self,
        connection_gen: u64,
        submit_gen: u64,
        target_key: &DelegateAfTargetKey,
        result: Result<DelegateAfOutcome, String>,
    ) -> bool {
        if self.connection_gen != connection_gen
            || self.submit_gen != submit_gen
            || self.target_key.as_ref() != Some(target_key)
        {
            return false;
        }
        self.submitting = false;
        match result {
            Ok(outcome) => {
                if matches!(outcome, DelegateAfOutcome::Delegated { .. }) {
                    self.task_input.clear();
                }
                self.result = Some(outcome);
                self.result_target_key = Some(target_key.clone());
                self.error_message = None;
                self.error_target_key = None;
            }
            Err(err) => {
                self.result = None;
                self.result_target_key = None;
                self.error_message = Some(err);
                self.error_target_key = Some(target_key.clone());
            }
        }
        true
    }

    pub fn build_bot_request(
        &self,
        bot_project_id: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Option<BotDelegateAfRequest> {
        let project_id = self.effective_project_id(bot_project_id)?;
        let task = self.task_input.text().trim();
        if task.is_empty() {
            return None;
        }
        Some(BotDelegateAfRequest {
            task: task.to_string(),
            project_id,
            composition: self.chosen_composition.clone(),
            conversation_id: conversation_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        })
    }

    pub fn build_room_request(
        &self,
        eligible_member_ids: &[String],
    ) -> Option<RoomDelegateAfRequest> {
        let project_id = self.effective_project_id(None)?;
        let bot_id = self.effective_room_bot_id(eligible_member_ids)?;
        let task = self.task_input.text().trim();
        if task.is_empty() {
            return None;
        }
        Some(RoomDelegateAfRequest {
            task: task.to_string(),
            project_id,
            composition: self.chosen_composition.clone(),
            bot_id: Some(bot_id),
        })
    }

    pub fn format_compositions_error(&self, english: bool) -> Option<String> {
        let err = self.compositions_error.as_deref()?;
        Some(localize_delegate_error(err, english).1)
    }

    pub fn format_status(&self, english: bool) -> Option<(DelegateAfTone, String)> {
        if let Some(err) = self.error_message.as_deref()
            && self.error_target_key == self.target_key
        {
            return Some(localize_delegate_error(err, english));
        }
        if self.result_target_key != self.target_key {
            return None;
        }
        let outcome = self.result.as_ref()?;
        Some(format_delegate_outcome(outcome, english))
    }
}

pub fn format_delegate_outcome(
    outcome: &DelegateAfOutcome,
    english: bool,
) -> (DelegateAfTone, String) {
    match outcome {
        DelegateAfOutcome::Delegated { af_run_id, branch } => {
            let mut parts = Vec::new();
            if !branch.trim().is_empty() {
                parts.push(branch.trim().to_string());
            }
            if let Some(run_id) = af_run_id.as_deref().filter(|s| !s.trim().is_empty()) {
                parts.push(format!("run {run_id}"));
            }
            let detail = if parts.is_empty() {
                String::new()
            } else {
                format!(" ({})", parts.join(" · "))
            };
            (
                DelegateAfTone::Success,
                if english {
                    format!("Coding run started{detail}")
                } else {
                    format!("코딩 작업을 시작했어요{detail}")
                },
            )
        }
        DelegateAfOutcome::NotDelegated { reason } => {
            let clean = reason.trim();
            (
                DelegateAfTone::Warning,
                if clean.is_empty() {
                    if english {
                        "Not delegated yet.".to_string()
                    } else {
                        "바로 맡기지 않고 확인이 필요해요.".to_string()
                    }
                } else if english {
                    format!("Not delegated: {clean}")
                } else {
                    format!("바로 맡기지 못했어요: {clean}")
                },
            )
        }
        DelegateAfOutcome::Refused { code, message, .. } => {
            let text = match code.as_deref() {
                Some("approval_required") => {
                    if english {
                        "Approval is required before delegating this run.".to_string()
                    } else {
                        "이 작업을 맡기려면 승인이 필요해요.".to_string()
                    }
                }
                Some("bot_not_active") => {
                    if english {
                        "This bot is not active.".to_string()
                    } else {
                        "봇이 활성 상태가 아니에요.".to_string()
                    }
                }
                Some("scope_paused") => {
                    if english {
                        "This bot scope is paused.".to_string()
                    } else {
                        "이 봇의 실행 범위가 멈춤 상태예요.".to_string()
                    }
                }
                Some("host_boot_hold") => {
                    if english {
                        "Host is holding new runs until resumed.".to_string()
                    } else {
                        "호스트가 재개 대기 중이라 새 작업을 시작할 수 없어요.".to_string()
                    }
                }
                Some("room_archived") => {
                    if english {
                        "Cannot delegate from an archived room.".to_string()
                    } else {
                        "보관된 방에서는 코딩을 맡길 수 없어요.".to_string()
                    }
                }
                Some("tainted_room_confirmation_required") => {
                    if english {
                        "This room has external input and requires owner confirmation.".to_string()
                    } else {
                        "외부 입력이 섞인 방이라 소유자 확인이 필요해요.".to_string()
                    }
                }
                Some("owner_confirmation_forbidden") => {
                    if english {
                        "Only the room owner can confirm tainted room delegation.".to_string()
                    } else {
                        "방 소유자만 외부 입력이 섞인 방의 위임을 확인할 수 있어요.".to_string()
                    }
                }
                Some("bot_not_room_member") => {
                    if english {
                        "Selected bot is not an invited member of this room.".to_string()
                    } else {
                        "선택한 봇이 이 방의 초대된 멤버가 아니에요.".to_string()
                    }
                }
                Some("bot_id_required") => {
                    if english {
                        "Select an eligible member bot first.".to_string()
                    } else {
                        "먼저 위임 가능한 담당 봇을 선택해 주세요.".to_string()
                    }
                }
                Some("af_delegate_denied") => {
                    if english {
                        format!("Denied by delegation guard: {message}")
                    } else {
                        format!("위임 정책에서 거절됐어요: {message}")
                    }
                }
                Some("estop_active") => {
                    if english {
                        "Emergency stop is active.".to_string()
                    } else {
                        "전체 정지가 켜져 있어요.".to_string()
                    }
                }
                _ => {
                    if english {
                        format!("Delegation failed: {message}")
                    } else {
                        format!("코딩 맡기기 실패: {message}")
                    }
                }
            };
            (DelegateAfTone::Error, text)
        }
    }
}

pub struct DelegateAfGate {
    pub connected: bool,
    pub read_only: bool,
    pub scope_unverified: bool,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub has_projects: bool,
    pub english: bool,
}

fn common_disabled_reason(gate: &DelegateAfGate) -> Option<&'static str> {
    if !gate.connected {
        return Some(if gate.english {
            "Disconnected from server."
        } else {
            "서버와 연결이 끊어졌어요."
        });
    }
    if gate.scope_unverified {
        return Some(if gate.english {
            "Verifying session permissions."
        } else {
            "세션 권한을 확인하는 중이에요."
        });
    }
    if gate.read_only {
        return Some(if gate.english {
            "Read-only view cannot delegate coding runs."
        } else {
            "읽기 전용 화면에서는 코딩을 맡길 수 없어요."
        });
    }
    if gate.host_mode != HostMode::Normal {
        return Some(if gate.english {
            "Host is paused or read-only."
        } else {
            "호스트가 대기 또는 읽기 전용 상태예요."
        });
    }
    if gate.estop_active {
        return Some(if gate.english {
            "Emergency stop is active."
        } else {
            "전체 정지가 켜져 있어요."
        });
    }
    None
}

pub fn disabled_reason_for_bot(
    gate: &DelegateAfGate,
    bot_state: &str,
    autonomy_level: u8,
) -> Option<&'static str> {
    if let Some(reason) = common_disabled_reason(gate) {
        return Some(reason);
    }
    if !bot_state.trim().eq_ignore_ascii_case("active") {
        return Some(if gate.english {
            "Bot is not active."
        } else {
            "봇이 활성 상태가 아니에요."
        });
    }
    if autonomy_level != 3 {
        return Some(if gate.english {
            "Only L3 autonomy bots can delegate coding runs without approval."
        } else {
            "L3 자율 권한 봇만 승인 없이 코딩을 맡길 수 있어요."
        });
    }
    if !gate.has_projects {
        return Some(if gate.english {
            "Add a project first."
        } else {
            "먼저 프로젝트를 추가해 주세요."
        });
    }
    None
}

pub fn disabled_reason_for_room(
    gate: &DelegateAfGate,
    room_state: &str,
    room_taint: u32,
    eligible_member_count: usize,
) -> Option<&'static str> {
    if let Some(reason) = common_disabled_reason(gate) {
        return Some(reason);
    }
    if room_state.trim().eq_ignore_ascii_case("ARCHIVED") {
        return Some(if gate.english {
            "Archived rooms cannot delegate coding runs."
        } else {
            "보관된 방에서는 코딩을 맡길 수 없어요."
        });
    }
    if room_taint != 0 {
        return Some(if gate.english {
            "Rooms with external input require owner confirmation before delegating."
        } else {
            "외부 입력이 섞인 방이라 소유자 확인 전에는 코딩을 맡길 수 없어요."
        });
    }
    if eligible_member_count == 0 {
        return Some(if gate.english {
            "Invite an active L3 bot member first."
        } else {
            "먼저 활성 상태의 L3 봇 멤버를 초대해 주세요."
        });
    }
    if !gate.has_projects {
        return Some(if gate.english {
            "Add a project first."
        } else {
            "먼저 프로젝트를 추가해 주세요."
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use desk_protocol::{AfCompositionKitStatus, AfCompositionSource};

    use super::*;

    fn sample_projects() -> Vec<DelegateAfProjectOption> {
        vec![
            DelegateAfProjectOption {
                id: "proj-a".to_string(),
                name: "Alpha".to_string(),
            },
            DelegateAfProjectOption {
                id: "proj-b".to_string(),
                name: "Beta".to_string(),
            },
            DelegateAfProjectOption {
                id: "proj-c".to_string(),
                name: "Gamma".to_string(),
            },
        ]
    }

    fn sample_item(selector: &str, valid: bool, selectable: Option<bool>) -> AfCompositionItem {
        AfCompositionItem {
            id: selector.to_string(),
            selector: selector.to_string(),
            source: AfCompositionSource::Builtin,
            read_only: true,
            cloneable: false,
            label: selector.to_string(),
            summary: String::new(),
            disposition: None,
            rel_path: None,
            yaml: None,
            clone_yaml: None,
            sha256: None,
            valid,
            digest_expanded: None,
            fuel_bound: None,
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: None,
            pinned: false,
            selectable,
            blocked_reason: (selectable == Some(false)).then(|| "Blocked by policy".to_string()),
            team_pin_conflict: None,
        }
    }

    fn sample_list(project: &str, items: Vec<AfCompositionItem>) -> AfCompositionListResponse {
        AfCompositionListResponse {
            project: project.to_string(),
            kit: AfCompositionKitStatus::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            builtins: items,
            customs: Vec::new(),
        }
    }

    #[test]
    fn default_project_prefers_bot_binding_and_resets_across_target_switches() {
        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        let first_load = state
            .toggle_open(
                DelegateAfTargetKey::Bot("bot-a".to_string()),
                Some("proj-b"),
                true,
            )
            .expect("should load compositions for bot-a");
        assert_eq!(first_load.0, "proj-b");

        let applied = state.apply_compositions_result(
            0,
            first_load.1,
            "proj-b",
            Ok(sample_list(
                "proj-b",
                vec![
                    sample_item("builtin:ok", true, Some(true)),
                    sample_item("builtin:blocked", true, Some(false)),
                    sample_item("builtin:invalid", false, Some(true)),
                ],
            )),
        );
        assert!(applied);
        assert_eq!(state.compositions.len(), 2);
        state.select_composition(Some("builtin:blocked".to_string()));
        assert_eq!(state.chosen_composition, None);
        state.select_composition(Some("builtin:ok".to_string()));
        assert_eq!(state.chosen_composition.as_deref(), Some("builtin:ok"));

        let next_load = state
            .select_project("proj-a".to_string(), true)
            .expect("project switch reloads compositions");
        assert_eq!(next_load.0, "proj-a");
        assert_eq!(state.chosen_composition, None);
        assert!(state.compositions.is_empty());

        let bot_c_load = state
            .toggle_open(
                DelegateAfTargetKey::Bot("bot-c".to_string()),
                Some("proj-c"),
                true,
            )
            .expect("bot-c switch loads bot-c default project");
        assert_eq!(bot_c_load.0, "proj-c");
        assert_eq!(state.chosen_project_id.as_deref(), Some("proj-c"));
        assert_eq!(state.chosen_composition, None);
        assert!(state.compositions.is_empty());

        let stale = state.apply_compositions_result(
            0,
            first_load.1,
            "proj-b",
            Ok(sample_list(
                "proj-b",
                vec![sample_item("builtin:old", true, Some(true))],
            )),
        );
        assert!(!stale);

        state.sync_connection_generation(1);
        assert_eq!(state.chosen_project_id, None);
        assert_eq!(state.compositions_project_id, None);
        let reload = state
            .toggle_open(
                DelegateAfTargetKey::Bot("bot-c".to_string()),
                Some("proj-c"),
                true,
            )
            .expect("reopen after reconnect reloads compositions");
        assert_eq!(reload.0, "proj-c");
    }

    #[test]
    fn unavailable_loader_never_strands_compositions_loading() {
        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        let load = state.toggle_open(
            DelegateAfTargetKey::Bot("bot-1".to_string()),
            Some("proj-a"),
            false,
        );
        assert!(load.is_none());
        assert!(!state.compositions_loading);
        assert!(state.select_project("proj-b".to_string(), false).is_none());
        assert!(!state.compositions_loading);
    }

    #[test]
    fn fences_late_submit_responses_across_target_and_connection_changes() {
        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        let bot_a = DelegateAfTargetKey::Bot("bot-a".to_string());
        let bot_b = DelegateAfTargetKey::Bot("bot-b".to_string());
        state.toggle_open(bot_a.clone(), None, true);
        state.task_input.replace_text_in_range(None, "Fix bug");
        let (conn_1, sub_1) = state.begin_submit(bot_a.clone());
        assert!(state.submitting);

        state.on_target_switched(Some(bot_b.clone()));
        assert!(!state.submitting);
        assert_eq!(state.task_input.text(), "");
        assert!(!state.apply_submit_result(
            conn_1,
            sub_1,
            &bot_a,
            Ok(DelegateAfOutcome::Delegated {
                af_run_id: Some("run-stale".to_string()),
                branch: "feat/stale".to_string(),
            }),
        ));
        assert!(state.result.is_none());

        state.toggle_open(bot_b.clone(), None, true);
        state.task_input.replace_text_in_range(None, "Ship fix");
        let (conn_2, sub_2) = state.begin_submit(bot_b.clone());
        assert!(state.sync_connection_generation(conn_2 + 1));
        assert!(!state.submitting);
        assert!(!state.apply_submit_result(
            conn_2,
            sub_2,
            &bot_b,
            Ok(DelegateAfOutcome::Delegated {
                af_run_id: Some("run-old-conn".to_string()),
                branch: "feat/old".to_string(),
            }),
        ));
        assert!(state.result.is_none());
        assert_eq!(state.task_input.text(), "");

        state.task_input.replace_text_in_range(None, "Ship fix");
        let (conn_3, sub_3) = state.begin_submit(bot_b.clone());
        assert!(state.apply_submit_result(
            conn_3,
            sub_3,
            &bot_b,
            Ok(DelegateAfOutcome::Refused {
                status: 409,
                code: Some("approval_required".to_string()),
                message: "Approval required".to_string(),
            }),
        ));
        assert!(!state.submitting);
        assert_eq!(state.task_input.text(), "Ship fix");
        let (tone, msg) = state.format_status(false).expect("status message");
        assert_eq!(tone, DelegateAfTone::Error);
        assert!(msg.contains("승인"));
    }

    #[test]
    fn eligibility_room_explicit_bot_and_real_error_codes_hold() {
        let gate = |connected, read_only, english| DelegateAfGate {
            connected,
            read_only,
            scope_unverified: false,
            host_mode: HostMode::Normal,
            estop_active: false,
            has_projects: true,
            english,
        };
        assert!(disabled_reason_for_bot(&gate(false, false, false), "active", 3).is_some());
        assert!(disabled_reason_for_bot(&gate(true, true, true), "active", 3).is_some());
        assert!(disabled_reason_for_bot(&gate(true, false, false), "idle", 3).is_some());
        assert!(disabled_reason_for_bot(&gate(true, false, false), "paused", 3).is_some());
        assert!(disabled_reason_for_bot(&gate(true, false, false), "active", 2).is_some());
        assert_eq!(
            disabled_reason_for_bot(&gate(true, false, false), "active", 3),
            None
        );

        assert!(disabled_reason_for_room(&gate(true, false, true), "ARCHIVED", 0, 1).is_some());
        assert!(disabled_reason_for_room(&gate(true, false, false), "OPEN", 1, 1).is_some());
        assert!(disabled_reason_for_room(&gate(true, false, false), "OPEN", 0, 0).is_some());
        assert_eq!(
            disabled_reason_for_room(&gate(true, false, false), "OPEN", 0, 1),
            None
        );

        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        state.task_input.replace_text_in_range(None, "Ship fix");
        let eligible = vec!["bot-l3".to_string()];
        assert!(state.build_room_request(&eligible).is_none());
        state.select_room_bot(Some("bot-l3".to_string()), &eligible);
        let req = state
            .build_room_request(&eligible)
            .expect("explicit member bot_id request");
        assert_eq!(req.bot_id.as_deref(), Some("bot-l3"));
        state.prune_room_bot_selection(&[]);
        assert!(state.chosen_room_bot_id.is_none());

        for code in [
            "estop_active",
            "af_delegate_denied",
            "scope_paused",
            "approval_required",
            "tainted_room_confirmation_required",
            "bot_not_active",
            "room_archived",
            "bot_not_room_member",
            "bot_id_required",
            "host_boot_hold",
            "owner_confirmation_forbidden",
        ] {
            let (tone, msg) = format_delegate_outcome(
                &DelegateAfOutcome::Refused {
                    status: 409,
                    code: Some(code.to_string()),
                    message: "server detail".to_string(),
                },
                false,
            );
            assert_eq!(tone, DelegateAfTone::Error);
            assert!(!msg.is_empty());
        }

        let (timeout_tone, timeout_msg) = localize_delegate_error("request timed out", false);
        assert_eq!(timeout_tone, DelegateAfTone::Warning);
        assert!(timeout_msg.contains("프로젝트 보드"));
        let (_, disc_msg) = localize_delegate_error("Not connected to server", false);
        assert!(disc_msg.contains("연결"));
        let (_, proj_msg) =
            localize_delegate_error("Unexpected composition list project: p-other", false);
        assert!(proj_msg.contains("p-other"));
    }

    #[test]
    fn clear_focus_unmarks_active_ime_and_sync_projects_reloads_fallback() {
        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        state.toggle_open(
            DelegateAfTargetKey::Bot("bot-1".to_string()),
            Some("proj-b"),
            true,
        );
        state.task_focused = true;
        state
            .task_input
            .replace_and_mark_text_in_range(None, "한", None);
        assert!(state.task_input.is_composing());
        state.clear_focus();
        assert!(!state.task_focused);
        assert!(!state.task_input.is_composing());

        let reload = state
            .sync_projects(
                vec![DelegateAfProjectOption {
                    id: "proj-c".to_string(),
                    name: "Gamma".to_string(),
                }],
                None,
                true,
            )
            .expect("open panel reloads fallback project after previous project disappears");
        assert_eq!(reload.0, "proj-c");
        assert_eq!(state.chosen_project_id.as_deref(), Some("proj-c"));
        state.compositions_error = Some("Unexpected composition list project: proj-x".to_string());
        let localized = state
            .format_compositions_error(false)
            .expect("localized compositions error");
        assert!(localized.contains("다른 프로젝트"));
    }

    #[test]
    fn filters_custom_compositions_by_kit_capabilities_and_clears_hidden_selection() {
        let make_custom = |selector: &str, disposition: AfCompositionDisposition, valid: bool| {
            let mut item = sample_item(selector, valid, Some(true));
            item.source = AfCompositionSource::Custom;
            item.read_only = false;
            item.disposition = Some(disposition);
            item
        };
        let make_list = |kit: AfCompositionKitStatus| AfCompositionListResponse {
            project: "proj-a".to_string(),
            kit,
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            builtins: vec![sample_item("builtin:ok", true, Some(true))],
            customs: vec![
                make_custom("custom:pr", AfCompositionDisposition::Pr, true),
                make_custom("custom:report", AfCompositionDisposition::Report, true),
                make_custom("custom:invalid", AfCompositionDisposition::Pr, false),
            ],
        };

        let mut state = DelegateAfState::default();
        state.sync_projects(sample_projects(), None, false);
        let load = state
            .toggle_open(
                DelegateAfTargetKey::Bot("bot-a".to_string()),
                Some("proj-a"),
                true,
            )
            .expect("load compositions");

        fn selectors(state: &DelegateAfState) -> Vec<&str> {
            state
                .compositions
                .iter()
                .map(|item| item.selector.as_str())
                .collect()
        }

        assert!(state.apply_compositions_result(
            0,
            load.1,
            "proj-a",
            Ok(make_list(AfCompositionKitStatus::default())),
        ));
        assert_eq!(selectors(&state), vec!["builtin:ok"]);

        let load = state.begin_compositions_load("proj-a");
        assert!(state.apply_compositions_result(
            0,
            load.1,
            "proj-a",
            Ok(make_list(AfCompositionKitStatus {
                version: Some("2.0.0-alpha.3".to_string()),
                capabilities: vec!["afdesk/5".to_string(), "afdesk/12".to_string()],
                supports_custom_workflows: true,
                supports_custom_report_workflows: true,
                differs_from_machine: Some(false),
            })),
        ));
        assert_eq!(
            selectors(&state),
            vec!["builtin:ok", "custom:pr", "custom:report"]
        );
        state.select_composition(Some("custom:report".to_string()));
        assert_eq!(state.chosen_composition.as_deref(), Some("custom:report"));

        let load = state.begin_compositions_load("proj-a");
        assert!(state.apply_compositions_result(
            0,
            load.1,
            "proj-a",
            Ok(make_list(AfCompositionKitStatus {
                version: Some("2.0.0-alpha.2".to_string()),
                capabilities: vec!["afdesk/5".to_string()],
                supports_custom_workflows: true,
                supports_custom_report_workflows: false,
                differs_from_machine: Some(true),
            })),
        ));
        assert_eq!(selectors(&state), vec!["builtin:ok", "custom:pr"]);
        assert_eq!(state.chosen_composition, None);

        state.select_composition(Some("custom:pr".to_string()));
        assert_eq!(state.chosen_composition.as_deref(), Some("custom:pr"));
        let load = state.begin_compositions_load("proj-a");
        assert!(state.apply_compositions_result(
            0,
            load.1,
            "proj-a",
            Ok(make_list(AfCompositionKitStatus::default())),
        ));
        assert_eq!(selectors(&state), vec!["builtin:ok"]);
        assert_eq!(state.chosen_composition, None);
    }
}
