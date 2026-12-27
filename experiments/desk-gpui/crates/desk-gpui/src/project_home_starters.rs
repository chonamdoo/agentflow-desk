use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, KeyDownEvent, Keystroke,
    MouseButton, ParentElement, Radians, SharedString, Stateful, Styled, Svg, Transformation,
    Window, div, prelude::*, px, radians, rgb, rgba,
};

#[cfg(feature = "test-support")]
pub use crate::composer::{ComposerAttachment, ComposerAttachmentKind, ComposerBuffer};
#[cfg(not(feature = "test-support"))]
use crate::composer::{ComposerAttachment, ComposerBuffer};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    StatusTone, ThemePalette, border, component_size, modal_layout, primary_action_style,
    project_home_layout, radius, space, type_scale,
};
#[cfg(feature = "test-support")]
pub use crate::thread_pane::chat_send::{Chat, Origin};
#[cfg(not(feature = "test-support"))]
use crate::thread_pane::chat_send::{Chat, Origin};
use crate::ui_components::{render_modal_scrim, render_secondary_button};

pub const HOME_TITLE: &str = "무엇을 도와드릴까요?";
pub const HOME_SUBTITLE: &str = "한 줄의 메모부터 함께 시작해요.";
pub const STARTER_EDIT_HINT: &str = "보내기 전에 내용을 고칠 수 있어요.";
pub const PROJECT_NEUTRAL_SUBTITLE: &str = "목표나 아이디어를 한 줄로 적어 보세요.";
pub const DRAFT_PREVIEW_MAX_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterGridLayout {
    ThreeColumn,
    SingleColumn,
}

pub fn resolve_starter_grid_layout(workspace_width: f32) -> StarterGridLayout {
    if workspace_width < project_home_layout::STARTER_GRID_MIN {
        StarterGridLayout::SingleColumn
    } else {
        StarterGridLayout::ThreeColumn
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterAction {
    FillDraft { prompt: &'static str },
    OpenProjectResumePicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarterCardSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub(crate) icon: IconName,
    pub action: StarterAction,
}

const HOME_STARTERS: [StarterCardSpec; 3] = [
    StarterCardSpec {
        id: "home-starter-polish-writing",
        title: "글 다듬기",
        icon: IconName::Pencil,
        action: StarterAction::FillDraft {
            prompt: "금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘.",
        },
    },
    StarterCardSpec {
        id: "home-starter-organize-todos",
        title: "할 일 정리하기",
        icon: IconName::Check,
        action: StarterAction::FillDraft {
            prompt: "내일 회의 준비를 도와줘. 안건 정리, 자료 공유, 참석자 확인을 할 일로 만들어 줘.",
        },
    },
    StarterCardSpec {
        id: "home-starter-resume-project",
        title: "프로젝트 이어가기",
        icon: IconName::Folder,
        action: StarterAction::OpenProjectResumePicker,
    },
];

const PROJECT_NEUTRAL_STARTERS: [StarterCardSpec; 3] = [
    StarterCardSpec {
        id: "project-starter-first-sentence",
        title: "첫 문장 써 보기",
        icon: IconName::Pencil,
        action: StarterAction::FillDraft {
            prompt: "어떤 글을 쓸지 정하는 질문을 해 줘.",
        },
    },
    StarterCardSpec {
        id: "project-starter-prioritize",
        title: "순서 정하기",
        icon: IconName::Check,
        action: StarterAction::FillDraft {
            prompt: "우선순위를 정할 수 있도록 질문해 줘.",
        },
    },
    StarterCardSpec {
        id: "project-starter-collect-ideas",
        title: "아이디어 모으기",
        icon: IconName::Sparkles,
        action: StarterAction::FillDraft {
            prompt: "아이디어를 모으려면 무엇부터 정하면 좋을까?",
        },
    },
];

pub fn home_starter_cards() -> &'static [StarterCardSpec; 3] {
    &HOME_STARTERS
}

pub fn project_neutral_starter_cards() -> &'static [StarterCardSpec; 3] {
    &PROJECT_NEUTRAL_STARTERS
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DraftTargetKey {
    Home,
    Project(String),
    Session(String),
    Bot(String),
    Room(String),
}

pub fn resolve_project_thread_target(
    project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_mode: bool,
) -> DraftTargetKey {
    if !new_task_draft_mode
        && let Some(sid) = active_session_id
        && orchestrator_session_id != Some(sid)
    {
        return DraftTargetKey::Session(sid.to_string());
    }
    project_id
        .map(|pid| DraftTargetKey::Project(pid.to_string()))
        .unwrap_or(DraftTargetKey::Home)
}

pub fn resolve_thread_draft_owner(
    project_mode: bool,
    project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_mode: bool,
) -> DraftTargetKey {
    if !new_task_draft_mode && let Some(sid) = active_session_id {
        return if orchestrator_session_id == Some(sid) {
            DraftTargetKey::Home
        } else {
            DraftTargetKey::Session(sid.to_string())
        };
    }
    if project_mode || new_task_draft_mode {
        return resolve_project_thread_target(project_id, None, None, new_task_draft_mode);
    }
    DraftTargetKey::Home
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusThreadTarget {
    Home,
    Project { reload_orchestrator: bool },
}

pub fn resolve_focus_thread_target(
    active_project_id: Option<&str>,
    active_session_id: Option<&str>,
    orchestrator_session_id: Option<&str>,
    new_task_draft_project: Option<&str>,
    active_session_owner: Option<Option<&str>>,
) -> FocusThreadTarget {
    let Some(project_id) = active_project_id else {
        return FocusThreadTarget::Home;
    };
    if new_task_draft_project.is_some_and(|draft| draft != project_id) {
        return FocusThreadTarget::Project {
            reload_orchestrator: true,
        };
    }
    let new_task_draft_mode = new_task_draft_project.is_some();
    let on_orchestrator = match (active_session_id, orchestrator_session_id) {
        (Some(active), Some(orchestrator)) => active == orchestrator,
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    };
    if !new_task_draft_mode
        && !on_orchestrator
        && active_session_id.is_some()
        && active_session_owner.is_some_and(|owner| owner != Some(project_id))
    {
        return FocusThreadTarget::Home;
    }
    FocusThreadTarget::Project {
        reload_orchestrator: on_orchestrator && !new_task_draft_mode,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DraftConnectionScope {
    InitialUnbound,
    Disconnected,
    Pending(u64),
    Bound(Arc<str>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScopedDraftOwnerKey {
    pub scope: DraftConnectionScope,
    pub project_id: Option<String>,
    pub target: DraftTargetKey,
}

impl ScopedDraftOwnerKey {
    pub fn new(
        scope: DraftConnectionScope,
        project_id: Option<String>,
        target: DraftTargetKey,
    ) -> Self {
        Self {
            scope,
            project_id,
            target,
        }
    }

    pub fn unbound(target: DraftTargetKey) -> Self {
        let project_id = match &target {
            DraftTargetKey::Project(project_id) => Some(project_id.clone()),
            _ => None,
        };
        Self {
            scope: DraftConnectionScope::InitialUnbound,
            project_id,
            target,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedComposerDraft {
    pub text: String,
    pub cursor_utf8: usize,
    pub attachments: Vec<ComposerAttachment>,
}

#[derive(Debug, Clone)]
pub struct IsolatedDraftStore {
    drafts: HashMap<ScopedDraftOwnerKey, IsolatedComposerDraft>,
    active_owner: Option<ScopedDraftOwnerKey>,
    current_scope: DraftConnectionScope,
    checkpointed: bool,
    awaiting_scope_confirmation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneDraftChange {
    Unchanged,
    FromDraft(Option<IsolatedComposerDraft>),
    BetweenNewDrafts(Option<IsolatedComposerDraft>),
    FromSession(Option<IsolatedComposerDraft>),
    ServerChanged,
}

pub fn classify_pane_draft_change(
    synced: Option<&Origin>,
    now: Option<&Origin>,
    outgoing: impl FnOnce(&Origin) -> Option<IsolatedComposerDraft>,
) -> PaneDraftChange {
    let (Some(synced), Some(now)) = (synced, now) else {
        return PaneDraftChange::Unchanged;
    };
    if synced == now {
        return PaneDraftChange::Unchanged;
    }
    if synced.server != now.server {
        return PaneDraftChange::ServerChanged;
    }
    match synced.chat {
        Chat::New(_) if matches!(now.chat, Chat::New(_)) => {
            PaneDraftChange::BetweenNewDrafts(outgoing(synced))
        }
        Chat::New(_) => PaneDraftChange::FromDraft(outgoing(synced)),
        Chat::Existing(_) => PaneDraftChange::FromSession(outgoing(synced)),
    }
}

enum OwnerSettle {
    Keep,
    Restore,
    RestoreOrKeep,
}

impl Default for IsolatedDraftStore {
    fn default() -> Self {
        Self::new()
    }
}

impl IsolatedDraftStore {
    pub fn new() -> Self {
        Self::with_active_target(DraftTargetKey::Home)
    }

    pub fn empty() -> Self {
        Self {
            drafts: HashMap::new(),
            active_owner: None,
            current_scope: DraftConnectionScope::InitialUnbound,
            checkpointed: false,
            awaiting_scope_confirmation: false,
        }
    }

    pub fn with_active_target(target: DraftTargetKey) -> Self {
        Self {
            drafts: HashMap::new(),
            active_owner: Some(ScopedDraftOwnerKey::unbound(target)),
            current_scope: DraftConnectionScope::InitialUnbound,
            checkpointed: false,
            awaiting_scope_confirmation: false,
        }
    }

    pub fn current_scope(&self) -> &DraftConnectionScope {
        &self.current_scope
    }

    pub fn is_awaiting_scope_confirmation(&self) -> bool {
        self.awaiting_scope_confirmation
    }

    pub fn confirm_connection_scope(&mut self) {
        if matches!(self.current_scope, DraftConnectionScope::Bound(_)) {
            self.awaiting_scope_confirmation = false;
        }
    }

    pub fn restore_if_absent(
        &mut self,
        owner: ScopedDraftOwnerKey,
        text: String,
        attachments: Vec<ComposerAttachment>,
    ) -> bool {
        if (text.is_empty() && attachments.is_empty())
            || self.active_owner.as_ref() == Some(&owner)
            || self.drafts.contains_key(&owner)
        {
            return false;
        }
        let cursor_utf8 = text.len();
        self.drafts.insert(
            owner,
            IsolatedComposerDraft {
                text,
                cursor_utf8,
                attachments,
            },
        );
        true
    }

    pub fn active_owner(&self) -> Option<&ScopedDraftOwnerKey> {
        self.active_owner.as_ref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn active_target(&self) -> Option<&DraftTargetKey> {
        self.active_owner.as_ref().map(|owner| &owner.target)
    }

    fn scoped_key_for_current_scope(&self, target: DraftTargetKey) -> ScopedDraftOwnerKey {
        let project_id = match &target {
            DraftTargetKey::Project(project_id) => Some(project_id.clone()),
            _ => None,
        };
        ScopedDraftOwnerKey::new(self.current_scope.clone(), project_id, target)
    }

    pub fn on_connection_scope_changed(
        &mut self,
        next_scope: DraftConnectionScope,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        if next_scope == DraftConnectionScope::Disconnected || self.current_scope == next_scope {
            return false;
        }
        if matches!(next_scope, DraftConnectionScope::Pending(_))
            && !matches!(self.current_scope, DraftConnectionScope::Bound(_))
        {
            return false;
        }
        if self.current_scope == DraftConnectionScope::InitialUnbound
            && matches!(next_scope, DraftConnectionScope::Bound(_))
        {
            let promoted: HashMap<ScopedDraftOwnerKey, IsolatedComposerDraft> = self
                .drafts
                .drain()
                .map(|(mut key, value)| {
                    if key.scope == DraftConnectionScope::InitialUnbound {
                        key.scope = next_scope.clone();
                    }
                    (key, value)
                })
                .collect();
            self.drafts = promoted;
            if let Some(active) = self.active_owner.as_mut()
                && active.scope == DraftConnectionScope::InitialUnbound
            {
                active.scope = next_scope.clone();
            }
            self.current_scope = next_scope;
            return false;
        }
        if let Some(prev) = self.active_owner.take()
            && !self.checkpointed
            && matches!(prev.scope, DraftConnectionScope::Bound(_))
        {
            self.save_scoped_current(prev, composer, attachments);
        }
        composer.clear();
        attachments.clear();
        self.checkpointed = false;
        self.current_scope = next_scope;
        self.awaiting_scope_confirmation = true;
        true
    }

    pub fn clear_active_owner(
        &mut self,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
        discard_previous: bool,
    ) {
        if let Some(prev) = self.active_owner.take() {
            if discard_previous {
                self.drafts.remove(&prev);
            } else if !self.checkpointed {
                self.save_scoped_current(prev, composer, attachments);
            }
        }
        self.checkpointed = false;
        composer.clear();
        attachments.clear();
    }

    pub fn purge_target_in_current_scope(&mut self, target: &DraftTargetKey) {
        self.drafts
            .retain(|key, _| !(key.scope == self.current_scope && &key.target == target));
    }

    pub fn append_text_to_target(&mut self, target: DraftTargetKey, added: &str) -> Option<String> {
        let added = added.trim();
        if added.is_empty() {
            return None;
        }
        let key = self.scoped_key_for_current_scope(target);
        let existing = self.drafts.get(&key).map(|d| d.text.as_str()).unwrap_or("");
        let next_text = append_side_chat_draft(existing, added);
        let cursor_utf8 = next_text.len();
        match self.drafts.get_mut(&key) {
            Some(draft) => {
                draft.text = next_text.clone();
                draft.cursor_utf8 = cursor_utf8;
            }
            None => {
                self.drafts.insert(
                    key,
                    IsolatedComposerDraft {
                        text: next_text.clone(),
                        cursor_utf8,
                        attachments: Vec::new(),
                    },
                );
            }
        }
        Some(next_text)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn prepare_prefill_target(
        &mut self,
        next: DraftTargetKey,
        composer: &ComposerBuffer,
        attachments: &[ComposerAttachment],
    ) -> bool {
        if composer.is_composing() {
            return false;
        }
        let next_scoped = self.scoped_key_for_current_scope(next);
        if let Some(prev) = self.active_owner.take()
            && prev != next_scoped
        {
            self.save_scoped_current(prev, composer, attachments);
        }
        self.drafts.remove(&next_scoped);
        self.active_owner = Some(next_scoped);
        true
    }

    fn save_scoped_current(
        &mut self,
        owner: ScopedDraftOwnerKey,
        composer: &ComposerBuffer,
        attachments: &[ComposerAttachment],
    ) {
        if composer.text().is_empty() && attachments.is_empty() {
            self.drafts.remove(&owner);
            return;
        }
        self.drafts.insert(
            owner,
            IsolatedComposerDraft {
                text: composer.text().to_string(),
                cursor_utf8: composer.cursor_utf8(),
                attachments: attachments.to_vec(),
            },
        );
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn save_current(
        &mut self,
        target: DraftTargetKey,
        composer: &ComposerBuffer,
        attachments: &[ComposerAttachment],
    ) {
        let key = self.scoped_key_for_current_scope(target);
        self.save_scoped_current(key, composer, attachments);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn switch_target(
        &mut self,
        next: DraftTargetKey,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        if composer.is_composing() {
            return false;
        }
        let next_scoped = self.scoped_key_for_current_scope(next);
        if self.active_owner.as_ref() == Some(&next_scoped) {
            return true;
        }
        if let Some(prev) = self.active_owner.take() {
            self.save_scoped_current(prev, composer, attachments);
        }
        self.restore_scoped_target(next_scoped, composer, attachments)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn switch_target_from(
        &mut self,
        current_owner: Option<DraftTargetKey>,
        next: DraftTargetKey,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        if self.active_owner.is_none() {
            self.active_owner = current_owner.map(|t| self.scoped_key_for_current_scope(t));
        }
        self.switch_target(next, composer, attachments)
    }

    pub fn is_checkpointed(&self) -> bool {
        self.checkpointed
    }

    pub fn checkpoint(&mut self, composer: &ComposerBuffer, attachments: &[ComposerAttachment]) {
        if composer.is_composing() {
            return;
        }
        if let Some(active) = self.active_owner.clone() {
            self.save_scoped_current(active, composer, attachments);
            self.checkpointed = true;
        }
    }

    pub fn transfer_scoped_owner(
        &mut self,
        next: ScopedDraftOwnerKey,
        change: PaneDraftChange,
        discard_previous: bool,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        self.settle_scoped_owner(next, change, composer, attachments, true, discard_previous)
    }

    pub fn adopt_scoped_owner(
        &mut self,
        next: ScopedDraftOwnerKey,
        change: PaneDraftChange,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        self.settle_scoped_owner(next, change, composer, attachments, false, false)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn transfer_owner(
        &mut self,
        next: DraftTargetKey,
        change: PaneDraftChange,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        let next_scoped = self.scoped_key_for_current_scope(next);
        self.settle_scoped_owner(next_scoped, change, composer, attachments, true, false)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn adopt_owner(
        &mut self,
        next: DraftTargetKey,
        change: PaneDraftChange,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        let next_scoped = self.scoped_key_for_current_scope(next);
        self.settle_scoped_owner(next_scoped, change, composer, attachments, false, false)
    }

    fn save_draft(&mut self, owner: ScopedDraftOwnerKey, draft: Option<IsolatedComposerDraft>) {
        match draft {
            Some(draft) if !draft.text.is_empty() || !draft.attachments.is_empty() => {
                self.drafts.insert(owner, draft);
            }
            _ => {
                self.drafts.remove(&owner);
            }
        }
    }

    fn settle_scoped_owner(
        &mut self,
        next: ScopedDraftOwnerKey,
        change: PaneDraftChange,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
        restore: bool,
        discard_previous: bool,
    ) -> bool {
        if self.awaiting_scope_confirmation || next.scope != self.current_scope {
            return false;
        }
        if composer.is_composing() && !discard_previous {
            return false;
        }
        let prev = self.active_owner.clone();
        let checkpointed = std::mem::take(&mut self.checkpointed);
        let settle = match change {
            PaneDraftChange::Unchanged => match prev {
                Some(prev) if prev != next => {
                    if discard_previous {
                        self.drafts.remove(&prev);
                    } else if restore && !checkpointed {
                        self.save_scoped_current(prev, composer, attachments);
                    }
                    OwnerSettle::Restore
                }
                None => OwnerSettle::RestoreOrKeep,
                Some(_) => OwnerSettle::Keep,
            },
            PaneDraftChange::BetweenNewDrafts(_)
                if prev.as_ref() == Some(&next)
                    && (!composer.text().is_empty() || !attachments.is_empty()) =>
            {
                OwnerSettle::Keep
            }
            PaneDraftChange::FromDraft(outgoing) | PaneDraftChange::BetweenNewDrafts(outgoing) => {
                if let Some(prev) = prev {
                    if discard_previous {
                        self.drafts.remove(&prev);
                    } else if !checkpointed {
                        self.save_draft(prev, outgoing);
                    }
                }
                OwnerSettle::RestoreOrKeep
            }
            PaneDraftChange::FromSession(outgoing) => match prev {
                Some(prev) if prev != next => {
                    if discard_previous {
                        self.drafts.remove(&prev);
                    } else if !checkpointed {
                        self.save_draft(prev, outgoing);
                    }
                    OwnerSettle::RestoreOrKeep
                }
                None => OwnerSettle::RestoreOrKeep,
                Some(_) => OwnerSettle::Keep,
            },
            PaneDraftChange::ServerChanged => {
                if let Some(prev) = prev
                    && discard_previous
                {
                    self.drafts.remove(&prev);
                }
                OwnerSettle::Restore
            }
        };
        let saved = self.drafts.remove(&next);
        match (restore, settle, saved) {
            (true, OwnerSettle::Restore | OwnerSettle::RestoreOrKeep, Some(saved)) => {
                set_composer_text_exact(composer, &saved.text, saved.cursor_utf8);
                *attachments = saved.attachments;
            }
            (true, OwnerSettle::Restore, None) => {
                composer.clear();
                attachments.clear();
            }
            _ => {}
        }
        self.active_owner = Some(next);
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    fn restore_scoped_target(
        &mut self,
        next: ScopedDraftOwnerKey,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        if composer.is_composing() {
            return false;
        }
        if let Some(saved) = self.drafts.remove(&next) {
            set_composer_text_exact(composer, &saved.text, saved.cursor_utf8);
            *attachments = saved.attachments;
        } else {
            composer.clear();
            attachments.clear();
        }
        self.active_owner = Some(next);
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn restore_target(
        &mut self,
        next: DraftTargetKey,
        composer: &mut ComposerBuffer,
        attachments: &mut Vec<ComposerAttachment>,
    ) -> bool {
        let next_scoped = self.scoped_key_for_current_scope(next);
        self.restore_scoped_target(next_scoped, composer, attachments)
    }
}

pub fn attachment_fingerprints(attachments: &[ComposerAttachment]) -> Vec<String> {
    attachments
        .iter()
        .map(|att| {
            format!(
                "{}:{}:{}",
                att.path.display(),
                att.size_bytes,
                att.media_type
            )
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftUndoSnapshot {
    pub target: DraftTargetKey,
    pub previous_text: String,
    pub previous_cursor_utf8: usize,
    pub previous_attachment_count: usize,
    pub applied_text: String,
    pub applied_attachment_ids: Vec<String>,
    pub applied_starter_title: &'static str,
}

impl DraftUndoSnapshot {
    pub fn matches_current_draft(
        &self,
        target: &DraftTargetKey,
        composer_text: &str,
        attachments: &[ComposerAttachment],
    ) -> bool {
        &self.target == target
            && composer_text == self.applied_text
            && attachment_fingerprints(attachments) == self.applied_attachment_ids
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingStarterPrompt {
    pub target: DraftTargetKey,
    pub starter_title: &'static str,
    pub prompt: &'static str,
    pub existing_draft_preview: String,
    pub existing_text_empty: bool,
    pub attachment_count: usize,
}

pub fn should_show_append_action(pending: &PendingStarterPrompt) -> bool {
    !pending.existing_text_empty
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StarterTapOutcome {
    BlockedByImeComposition,
    AppliedDirectly,
    NeedsProtectionConfirm(PendingStarterPrompt),
    OpenProjectPicker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterResolutionMode {
    Append,
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterModalResolveOutcome {
    NoPending,
    Cancelled,
    DiscardedTargetMismatch,
    KeptOpenForImeComposition,
    Applied,
}

pub fn format_draft_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

pub fn compose_appended_draft(existing: &str, starter_prompt: &str) -> String {
    if existing.is_empty() {
        starter_prompt.to_string()
    } else {
        format!("{existing}\n{starter_prompt}")
    }
}

pub fn append_side_chat_draft(existing: &str, added: &str) -> String {
    let kept = existing.trim_end();
    let added = added.trim();
    if added.is_empty() {
        return existing.to_string();
    }
    if kept.is_empty() {
        added.to_string()
    } else {
        format!("{kept}\n\n{added}")
    }
}

pub fn set_composer_text_cursor_end(composer: &mut ComposerBuffer, text: &str) {
    composer.clear();
    if !text.is_empty() {
        composer.replace_text_in_range(None, text);
    }
    composer.move_end();
}

fn set_composer_text_exact(composer: &mut ComposerBuffer, text: &str, cursor_utf8: usize) {
    composer.clear();
    if !text.is_empty() {
        composer.replace_text_in_range(None, text);
    }
    composer.set_cursor_utf8(cursor_utf8.min(composer.text().len()));
}

pub fn handle_starter_tap(
    target: DraftTargetKey,
    starter: &'static StarterCardSpec,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> StarterTapOutcome {
    if composer.is_composing() {
        return StarterTapOutcome::BlockedByImeComposition;
    }
    let prompt = match starter.action {
        StarterAction::OpenProjectResumePicker => return StarterTapOutcome::OpenProjectPicker,
        StarterAction::FillDraft { prompt } => prompt,
    };
    let existing = composer.text();
    if !existing.is_empty() || !attachments.is_empty() {
        return StarterTapOutcome::NeedsProtectionConfirm(PendingStarterPrompt {
            target,
            starter_title: starter.title,
            prompt,
            existing_draft_preview: format_draft_preview(existing, DRAFT_PREVIEW_MAX_CHARS),
            existing_text_empty: existing.is_empty(),
            attachment_count: attachments.len(),
        });
    }
    *undo_slot = Some(DraftUndoSnapshot {
        target,
        previous_text: String::new(),
        previous_cursor_utf8: 0,
        previous_attachment_count: 0,
        applied_text: prompt.to_string(),
        applied_attachment_ids: attachment_fingerprints(attachments),
        applied_starter_title: starter.title,
    });
    set_composer_text_cursor_end(composer, prompt);
    StarterTapOutcome::AppliedDirectly
}

pub fn resolve_pending_starter(
    pending: &PendingStarterPrompt,
    mode: StarterResolutionMode,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> bool {
    if composer.is_composing() {
        return false;
    }
    let previous_text = composer.text().to_string();
    let previous_cursor_utf8 = composer.cursor_utf8();
    let next_text = match mode {
        StarterResolutionMode::Append => compose_appended_draft(&previous_text, pending.prompt),
        StarterResolutionMode::Overwrite => pending.prompt.to_string(),
    };
    *undo_slot = Some(DraftUndoSnapshot {
        target: pending.target.clone(),
        previous_text,
        previous_cursor_utf8,
        previous_attachment_count: attachments.len(),
        applied_text: next_text.clone(),
        applied_attachment_ids: attachment_fingerprints(attachments),
        applied_starter_title: pending.starter_title,
    });
    set_composer_text_cursor_end(composer, &next_text);
    true
}

pub fn resolve_pending_starter_slot(
    pending_slot: &mut Option<PendingStarterPrompt>,
    current_target: &DraftTargetKey,
    mode: Option<StarterResolutionMode>,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> StarterModalResolveOutcome {
    let Some(pending) = pending_slot.as_ref() else {
        return StarterModalResolveOutcome::NoPending;
    };
    let Some(resolution) = mode else {
        *pending_slot = None;
        return StarterModalResolveOutcome::Cancelled;
    };
    if &pending.target != current_target {
        *pending_slot = None;
        return StarterModalResolveOutcome::DiscardedTargetMismatch;
    }
    if composer.is_composing() {
        return StarterModalResolveOutcome::KeptOpenForImeComposition;
    }
    let applied = resolve_pending_starter(pending, resolution, composer, attachments, undo_slot);
    if applied {
        *pending_slot = None;
        StarterModalResolveOutcome::Applied
    } else {
        StarterModalResolveOutcome::KeptOpenForImeComposition
    }
}

pub fn undo_last_starter_apply(
    target: &DraftTargetKey,
    composer: &mut ComposerBuffer,
    attachments: &[ComposerAttachment],
    undo_slot: &mut Option<DraftUndoSnapshot>,
) -> bool {
    if composer.is_composing() {
        return false;
    }
    let Some(snapshot) = undo_slot.as_ref() else {
        return false;
    };
    if &snapshot.target != target {
        return false;
    }
    if !snapshot.matches_current_draft(target, composer.text(), attachments) {
        *undo_slot = None;
        return false;
    }
    let Some(snapshot) = undo_slot.take() else {
        return false;
    };
    set_composer_text_exact(
        composer,
        &snapshot.previous_text,
        snapshot.previous_cursor_utf8,
    );
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeSessionHint {
    pub session_id: String,
    pub title: String,
    pub subtitle: String,
}

pub(crate) type StarterSelectAction = Arc<dyn Fn(&'static StarterCardSpec, &mut Window, &mut App)>;
pub(crate) type ResumeSessionAction = Arc<dyn Fn(String, &mut Window, &mut App)>;
pub(crate) type SimpleWindowAction = Arc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct StarterSurfaceCallbacks {
    pub on_select_starter: StarterSelectAction,
    pub on_resume_session: Option<ResumeSessionAction>,
    pub on_hide_problem: Option<ResumeSessionAction>,
    pub hide_problem_busy: bool,
    pub on_undo_starter: Option<SimpleWindowAction>,
}

pub(crate) struct DraftProtectionCallbacks {
    pub on_append: SimpleWindowAction,
    pub on_overwrite: SimpleWindowAction,
    pub on_cancel: SimpleWindowAction,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StarterTrailingGlyph {
    pub icon: IconName,
    pub rotation: Radians,
}

pub const STARTER_NORTH_EAST_TURN: f32 = std::f32::consts::FRAC_PI_4;

pub fn starter_trailing_glyph(action: StarterAction) -> StarterTrailingGlyph {
    match action {
        StarterAction::FillDraft { .. } => StarterTrailingGlyph {
            icon: IconName::ArrowUp,
            rotation: radians(STARTER_NORTH_EAST_TURN),
        },
        StarterAction::OpenProjectResumePicker => StarterTrailingGlyph {
            icon: IconName::ChevronRight,
            rotation: radians(0.),
        },
    }
}

fn render_starter_trailing(action: StarterAction, palette: &'static ThemePalette) -> Svg {
    let glyph = starter_trailing_glyph(action);
    icon_svg(
        glyph.icon,
        component_size::ICON_LG,
        Hsla::from(rgb(palette.fg3)),
    )
    .with_transformation(Transformation::rotate(glyph.rotation))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StarterDensity {
    Roomy,
    Condensed,
    Tight,
}

fn render_starter_cards_grid(
    density: StarterDensity,
    cards: &'static [StarterCardSpec; 3],
    layout: StarterGridLayout,
    palette: &'static ThemePalette,
    on_select: StarterSelectAction,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
) -> Div {
    if density == StarterDensity::Tight {
        return render_starter_label_row(cards, palette, on_select, layout_probe);
    }
    let mut grid = match layout {
        StarterGridLayout::ThreeColumn => div().w_full().flex().flex_row().gap(px(space::S3U)),
        StarterGridLayout::SingleColumn => div().w_full().flex().flex_col().gap(px(space::S2U)),
    };

    grid = grid.tab_group().when_some(layout_probe, |el, probe| {
        el.on_children_prepainted(record_children(
            probe,
            &[
                "project-starter-card",
                "project-starter-second",
                "project-starter-last",
            ],
        ))
    });
    for (index, starter) in cards.iter().enumerate() {
        let on_select = on_select.clone();
        let probe = layout_probe.filter(|_| index == 0);
        let card = match layout {
            StarterGridLayout::ThreeColumn => div()
                .when_some(probe, |el, probe| {
                    el.on_children_prepainted(record_children(
                        probe,
                        &["project-starter-top", "project-starter-label"],
                    ))
                })
                .id(starter.id)
                .flex_1()
                .min_w_0()
                .min_h(px(project_home_layout::STARTER_HEIGHT)),
            StarterGridLayout::SingleColumn => div()
                .when_some(probe, |el, probe| {
                    el.on_children_prepainted(record_children(
                        probe,
                        &[
                            "project-starter-icon",
                            "project-starter-label",
                            "project-starter-arrow",
                        ],
                    ))
                })
                .id(starter.id)
                .w_full(),
        }
        .tab_index(index as isize)
        .focus(|s| s.border_color(rgb(palette.ring)))
        .px(px(space::S4U))
        .py(px(match layout {
            StarterGridLayout::ThreeColumn => space::S4U,
            StarterGridLayout::SingleColumn if density != StarterDensity::Roomy => space::S1_5U,
            StarterGridLayout::SingleColumn => space::S3U,
        }))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(rgba(palette.line))
        .cursor_pointer()
        .flex()
        .gap(px(space::S3U))
        .when(layout == StarterGridLayout::ThreeColumn, |d| {
            d.flex_col().items_start().justify_between()
        })
        .when(layout == StarterGridLayout::SingleColumn, |d| {
            d.items_center()
        })
        .on_click(move |_, window, cx| on_select(starter, window, cx))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .when(layout == StarterGridLayout::ThreeColumn, |d| {
                    d.w_full().when_some(probe, |el, probe| {
                        el.on_children_prepainted(record_children(
                            probe,
                            &["project-starter-icon", "project-starter-arrow"],
                        ))
                    })
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .size(px(component_size::AVATAR_MD))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .child(icon_svg(
                            starter.icon,
                            component_size::ICON_LG,
                            Hsla::from(rgb(palette.fg2)),
                        )),
                )
                .when(layout == StarterGridLayout::ThreeColumn, |d| {
                    d.child(render_starter_trailing(starter.action, palette))
                }),
        )
        .child(
            match layout {
                StarterGridLayout::ThreeColumn => div().w_full(),
                StarterGridLayout::SingleColumn => div().flex_1(),
            }
            .min_w_0()
            .text_size(px(type_scale::BODY))
            .line_height(px(type_scale::LH_BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child(starter.title),
        )
        .when(layout == StarterGridLayout::SingleColumn, |d| {
            d.child(render_starter_trailing(starter.action, palette))
        });

        grid = grid.child(card);
    }

    grid
}

fn render_starter_label_row(
    cards: &'static [StarterCardSpec; 3],
    palette: &'static ThemePalette,
    on_select: StarterSelectAction,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
) -> Div {
    div()
        .w_full()
        .flex()
        .gap(px(space::S2U))
        .tab_group()
        .when_some(layout_probe, |row, probe| {
            row.on_children_prepainted(record_children(
                probe,
                &[
                    "project-starter-card",
                    "project-starter-second",
                    "project-starter-last",
                ],
            ))
        })
        .children(cards.iter().enumerate().map(|(index, starter)| {
            let on_select = on_select.clone();
            div()
                .id(starter.id)
                .tab_index(index as isize)
                .focus(|s| s.border_color(rgb(palette.ring)))
                .flex_1()
                .min_w_0()
                .h(px(component_size::CONTROL_MD))
                .px(px(space::S2U))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(rgba(palette.line))
                .cursor_pointer()
                .on_click(move |_, window, cx| on_select(starter, window, cx))
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(starter.title),
                )
        }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumeRowSpec {
    pub id: &'static str,
    pub tab_index: isize,
}

pub const HOME_RESUME_ROW: ResumeRowSpec = ResumeRowSpec {
    id: "home-starter-resume-row",
    tab_index: 0,
};

pub const PROJECT_PROBLEM_SESSION_ROW: ResumeRowSpec = ResumeRowSpec {
    id: "project-starter-problem-session-row",
    tab_index: 0,
};

fn render_resume_row(
    spec: ResumeRowSpec,
    hint: &ResumeSessionHint,
    palette: &'static ThemePalette,
    on_resume: ResumeSessionAction,
) -> Stateful<Div> {
    let sid = hint.session_id.clone();
    div()
        .id(spec.id)
        .tab_index(spec.tab_index)
        .focus(|s| s.border_color(rgb(palette.ring)))
        .w_full()
        .px(px(space::S3_5U))
        .py(px(space::S2_5U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_1())
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .on_click(move |_, window, cx| on_resume(sid.clone(), window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .truncate()
                        .child(SharedString::from(hint.title.clone())),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .truncate()
                        .child(SharedString::from(hint.subtitle.clone())),
                ),
        )
        .child(div().flex_shrink_0().child(icon_svg(
            IconName::ChevronRight,
            type_scale::UI,
            Hsla::from(rgb(palette.fg3)),
        )))
}

pub fn home_surface_undo_snapshot<'a>(
    snapshot: Option<&'a DraftUndoSnapshot>,
    target: &DraftTargetKey,
) -> Option<&'a DraftUndoSnapshot> {
    snapshot.filter(|snapshot| {
        matches!(target, DraftTargetKey::Home | DraftTargetKey::Session(_))
            && &snapshot.target == target
    })
}

pub fn project_surface_undo_snapshot<'a>(
    snapshot: Option<&'a DraftUndoSnapshot>,
    target: &DraftTargetKey,
) -> Option<&'a DraftUndoSnapshot> {
    snapshot.filter(|snapshot| &snapshot.target == target)
}

fn render_undo_banner(
    snapshot: &DraftUndoSnapshot,
    palette: &'static ThemePalette,
    on_undo: Option<SimpleWindowAction>,
) -> Div {
    let attachment_note = if snapshot.previous_attachment_count > 0 {
        format!(" · 첨부 {}개 유지됨", snapshot.previous_attachment_count)
    } else {
        String::new()
    };
    let mut row = div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(format!(
                    "'{}' 예시를 입력창에 넣었어요.{attachment_note}",
                    snapshot.applied_starter_title
                )),
        );
    if let Some(undo_cb) = on_undo {
        row = row.child(
            render_secondary_button("project-home-starter-undo", "되돌리기", palette)
                .on_click(move |_, window, cx| undo_cb(window, cx)),
        );
    }
    row
}

fn stacked_home_height(width: f32, resume: bool, undo: bool) -> f32 {
    let brand = crate::theme::SHELL_METRICS.home_logo_size(width) + space::S1_5U;
    stacked_starter_height(width, brand, resume, undo)
}

fn stacked_project_height(width: f32, problem: bool, undo: bool) -> f32 {
    let tile = if width < project_home_layout::DESKTOP_RAIL_MIN {
        0.
    } else {
        project_home_layout::HERO_TILE + space::S1_5U
    };
    stacked_starter_height(width, tile, problem, undo)
}

fn stacked_starter_height(width: f32, emblem: f32, resume: bool, undo: bool) -> f32 {
    let narrow = width < project_home_layout::DESKTOP_RAIL_MIN;
    let gap = if narrow { space::S2U } else { space::S3_5U };
    let padding = space::S2U + if narrow { space::S2U } else { space::S4U };
    let mut height = padding
        + emblem
        + type_scale::LH_HERO
        + gap
        + starter_cards_height(width, space::S3U)
        + gap
        + type_scale::LH_XS2;
    if !narrow {
        height += space::S1_5U + type_scale::LH_BODY;
    }
    if resume {
        height += RESUME_BLOCK_HEIGHT + gap;
    }
    if undo {
        height += UNDO_BLOCK_HEIGHT + gap;
    }
    height
}

const RESUME_BLOCK_HEIGHT: f32 = type_scale::LH_XS2
    + space::S1_5U
    + type_scale::LH_UI
    + space::S0_5U
    + type_scale::LH_XS2
    + 2. * (space::S2_5U + border::HAIRLINE);
const UNDO_BLOCK_HEIGHT: f32 = component_size::CONTROL_MD + 2. * (space::S2U + border::HAIRLINE);

fn starter_cards_height(width: f32, row_padding: f32) -> f32 {
    match resolve_starter_grid_layout(width) {
        StarterGridLayout::ThreeColumn => project_home_layout::STARTER_HEIGHT,
        StarterGridLayout::SingleColumn => {
            let count = home_starter_cards().len() as f32;
            count * (component_size::AVATAR_MD + 2. * (row_padding + border::HAIRLINE))
                + (count - 1.) * space::S2U
        }
    }
}

fn condensed_starter_height(width: f32, resume: bool, undo: bool) -> f32 {
    let surroundings = if undo {
        UNDO_BLOCK_HEIGHT
    } else {
        type_scale::LH_HERO + space::S1U + type_scale::LH_XS2
    };
    let mut height = space::S1U
        + surroundings
        + space::S1U
        + starter_cards_height(width, space::S1_5U)
        + space::S2U;
    if resume {
        height += RESUME_BLOCK_HEIGHT + space::S1U;
    }
    height
}

impl StarterDensity {
    fn shows_title(self, resume: bool, undo: bool) -> bool {
        match self {
            Self::Roomy => true,
            Self::Condensed => !undo,
            Self::Tight => !undo && !resume,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StarterSpace {
    pub width: f32,
    pub height: f32,
    pub login_banner: bool,
}

impl StarterSpace {
    fn density(self, roomy_height: f32, resume: bool, undo: bool) -> StarterDensity {
        if self.height <= 0. || self.height >= roomy_height {
            StarterDensity::Roomy
        } else if self.login_banner
            && self.height < condensed_starter_height(self.width, resume, undo)
        {
            StarterDensity::Tight
        } else {
            StarterDensity::Condensed
        }
    }
}

pub(crate) fn render_home_starter_surface(
    space: StarterSpace,
    resume_hint: Option<&ResumeSessionHint>,
    undo_snapshot: Option<&DraftUndoSnapshot>,
    active_target: &DraftTargetKey,
    palette: &'static ThemePalette,
    callbacks: StarterSurfaceCallbacks,
) -> Div {
    let workspace_width = space.width;
    let layout = resolve_starter_grid_layout(workspace_width);
    let undo = home_surface_undo_snapshot(undo_snapshot, active_target);
    let resume = resume_hint.zip(callbacks.on_resume_session);
    let density = space.density(
        stacked_home_height(workspace_width, resume.is_some(), undo.is_some()),
        resume.is_some(),
        undo.is_some(),
    );
    let condensed = density != StarterDensity::Roomy;
    let compact_vertical = condensed || workspace_width < project_home_layout::DESKTOP_RAIL_MIN;
    let shows_title = density.shows_title(resume.is_some(), undo.is_some());
    let vertical_gap = if condensed {
        space::S1U
    } else if compact_vertical {
        space::S2U
    } else {
        space::S3_5U
    };
    let top_pad = if condensed {
        space::S1U
    } else if compact_vertical {
        space::S2U
    } else {
        space::S4U
    };
    let mut inner = div()
        .w_full()
        .max_w(px(project_home_layout::CONTENT_MAX))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(vertical_gap))
        .when(shows_title, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .when(condensed, |d| d.flex_row().justify_center())
                    .when(!condensed, |d| d.flex_col())
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        crate::icons::brand_logo(if condensed {
                            crate::theme::SHELL_METRICS.sidebar.logo
                        } else {
                            crate::theme::SHELL_METRICS.home_logo_size(workspace_width)
                        })
                        .id("home-brand-logo"),
                    )
                    .child(
                        div()
                            .text_size(px(if compact_vertical {
                                type_scale::DISPLAY
                            } else {
                                project_home_layout::HEADLINE
                            }))
                            .line_height(px(type_scale::LH_HERO))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(HOME_TITLE),
                    )
                    .when(!compact_vertical, |row| {
                        row.child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .line_height(px(type_scale::LH_BODY))
                                .text_color(rgb(palette.fg3))
                                .child(HOME_SUBTITLE),
                        )
                    }),
            )
        });

    if let Some((hint, on_resume)) = resume {
        inner = inner.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("이어서 하기"),
                )
                .child(render_resume_row(HOME_RESUME_ROW, hint, palette, on_resume)),
        );
    }

    inner = inner
        .child(render_starter_cards_grid(
            density,
            home_starter_cards(),
            layout,
            palette,
            callbacks.on_select_starter,
            None,
        ))
        .when(shows_title && density != StarterDensity::Tight, |d| {
            d.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(STARTER_EDIT_HINT),
            )
        });

    if let Some(snapshot) = undo {
        inner = inner.child(render_undo_banner(
            snapshot,
            palette,
            callbacks.on_undo_starter,
        ));
    }

    render_starter_surface_frame(top_pad, inner, None)
}

fn render_starter_surface_frame(
    top_pad: f32,
    inner: Div,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
) -> Div {
    div()
        .w_full()
        .flex_grow()
        .flex_shrink_0()
        .px(px(space::S6U))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .when_some(layout_probe, |el, probe| {
            el.on_children_prepainted(record_children(probe, &["project-starter-content"]))
        })
        .child(inner.pt(px(top_pad)).pb(px(space::S2U)))
}

pub(crate) fn record_children(
    probe: &crate::bots_pane::LayoutProbe,
    keys: &'static [&'static str],
) -> impl Fn(Vec<gpui::Bounds<gpui::Pixels>>, &mut Window, &mut App) + use<> {
    let probe = Arc::clone(probe);
    move |children, _, _| {
        probe
            .lock()
            .expect("project layout probe")
            .extend(keys.iter().copied().zip(children));
    }
}

pub(crate) fn render_project_starter_surface(
    target: &DraftTargetKey,
    project_name: &str,
    layout_probe: Option<&crate::bots_pane::LayoutProbe>,
    space: StarterSpace,
    hints: (Option<&ResumeSessionHint>, Option<&DraftUndoSnapshot>),
    palette: &'static ThemePalette,
    callbacks: StarterSurfaceCallbacks,
) -> Div {
    let (resume_hint, undo_snapshot) = hints;
    let workspace_width = space.width;
    let layout = resolve_starter_grid_layout(workspace_width);
    let undo = project_surface_undo_snapshot(undo_snapshot, target);
    let problem = resume_hint.zip(callbacks.on_resume_session);
    let density = space.density(
        stacked_project_height(workspace_width, problem.is_some(), undo.is_some()),
        problem.is_some(),
        undo.is_some(),
    );
    let condensed = density != StarterDensity::Roomy;
    let compact_vertical = condensed || workspace_width < project_home_layout::DESKTOP_RAIL_MIN;
    let vertical_gap = if condensed {
        space::S1U
    } else if compact_vertical {
        space::S2U
    } else {
        space::S3_5U
    };
    let top_pad = if condensed {
        space::S1U
    } else if compact_vertical {
        space::S2U
    } else {
        space::S4U
    };
    let shows_title = density.shows_title(problem.is_some(), undo.is_some());
    let mut inner = div()
        .w_full()
        .max_w(px(project_home_layout::CONTENT_MAX))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(vertical_gap))
        .when(shows_title, |d| {
            d.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .when(!compact_vertical, |row| {
                        row.child(
                            div()
                                .size(px(project_home_layout::HERO_TILE))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s1))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .shadow(palette.lift_1())
                                .child(icon_svg(
                                    IconName::Folder,
                                    space::S5U,
                                    Hsla::from(rgb(palette.fg2)),
                                )),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(if compact_vertical {
                                type_scale::DISPLAY
                            } else {
                                project_home_layout::HEADLINE
                            }))
                            .line_height(px(type_scale::LH_HERO))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(SharedString::from(project_name.to_string())),
                    )
                    .when(!compact_vertical, |row| {
                        row.child(
                            div()
                                .text_size(px(type_scale::BODY))
                                .line_height(px(type_scale::LH_BODY))
                                .text_color(rgb(palette.fg3))
                                .child(PROJECT_NEUTRAL_SUBTITLE),
                        )
                    }),
            )
        });

    if let Some((hint, on_resume)) = problem {
        inner = inner.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .when_some(layout_probe, |el, probe| {
                    el.on_children_prepainted(record_children(
                        probe,
                        &[
                            "project-problem-heading",
                            "project-starter-problem-session-row",
                        ],
                    ))
                })
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("이전 작업 문제 확인하기"),
                )
                .child(crate::previous_problem::render_problem_card(
                    hint,
                    palette,
                    on_resume,
                    callbacks.on_hide_problem,
                    callbacks.hide_problem_busy,
                )),
        );
    }

    inner = inner
        .child(render_starter_cards_grid(
            density,
            project_neutral_starter_cards(),
            layout,
            palette,
            callbacks.on_select_starter,
            layout_probe,
        ))
        .when(shows_title && density != StarterDensity::Tight, |d| {
            d.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(STARTER_EDIT_HINT),
            )
        });

    if let Some(snapshot) = undo {
        inner = inner.child(render_undo_banner(
            snapshot,
            palette,
            callbacks.on_undo_starter,
        ));
    }

    render_starter_surface_frame(top_pad, inner, layout_probe)
}

pub fn draft_protection_tab_step(
    keystroke: &Keystroke,
    focused: Option<usize>,
    count: usize,
) -> Option<usize> {
    let modifiers = &keystroke.modifiers;
    if keystroke.key != "tab"
        || count == 0
        || modifiers.control
        || modifiers.alt
        || modifiers.platform
        || modifiers.function
    {
        return None;
    }
    Some(if modifiers.shift {
        focused.map_or(count - 1, |i| (i + count - 1) % count)
    } else {
        focused.map_or(0, |i| (i + 1) % count)
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModalPrimaryActionBox {
    pub padding_x: f32,
    pub padding_y: f32,
    pub border_width: f32,
}

pub const MODAL_PRIMARY_ACTION_BOX: ModalPrimaryActionBox = ModalPrimaryActionBox {
    padding_x: space::S3_5U - border::HAIRLINE,
    padding_y: space::S1_5U - border::HAIRLINE,
    border_width: border::HAIRLINE,
};

fn render_modal_primary_action(
    id: &'static str,
    label: &'static str,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let frame = MODAL_PRIMARY_ACTION_BOX;
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(frame.padding_x))
        .py(px(frame.padding_y))
        .border(px(frame.border_width))
        .border_color(action_bg)
        .focus(|s| s.border_color(rgb(palette.ring)))
        .rounded(px(radius::MD))
        .bg(action_bg)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(action_fg)
        .shadow(palette.lift_1())
        .cursor_pointer()
        .child(label)
}

pub(crate) fn render_draft_protection_modal(
    pending: &PendingStarterPrompt,
    focus_handle: &FocusHandle,
    action_focus: &[FocusHandle; 3],
    palette: &'static ThemePalette,
    callbacks: DraftProtectionCallbacks,
) -> Div {
    let (badge_fg, badge_bg, badge_border) = palette.badge_colors(StatusTone::Needs);
    let cancel_on_key = callbacks.on_cancel.clone();
    let cancel_on_click = callbacks.on_cancel;
    let overwrite_on_click = callbacks.on_overwrite;
    let append_on_click = callbacks.on_append;

    let show_append = should_show_append_action(pending);
    let handles = action_focus.clone();
    let mut dialog = div()
        .id("starter-draft-protection-dialog")
        .track_focus(focus_handle)
        .tab_group()
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let count = if show_append { 3 } else { 2 };
            let index = handles[..count]
                .iter()
                .position(|handle| handle.is_focused(window));
            if let Some(next) = draft_protection_tab_step(&event.keystroke, index, count) {
                handles[next].focus(window);
                cx.stop_propagation();
            } else if event.keystroke.key == "escape" {
                cancel_on_key(window, cx);
                cx.stop_propagation();
            } else if matches!(event.keystroke.key.as_str(), "enter" | "space")
                && index.is_some()
            {
                cx.stop_propagation();
            }
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .w_full()
        .max_w(px(modal_layout::LIMIT_SWITCH_MAX_WIDTH_PX))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child("작성 중인 초안을 보호할까요?"),
        )
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg2))
                .child(format!(
                    "'{}' 예시를 넣기 전에 기존 입력을 어떻게 처리할지 골라 주세요. 바로 전송하지 않아요.",
                    pending.starter_title
                )),
        );

    if !pending.existing_text_empty {
        dialog = dialog.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .line_height(px(type_scale::LH_XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("현재 작성 중인 초안"),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg))
                        .child(SharedString::from(pending.existing_draft_preview.clone())),
                ),
        );
    }

    if pending.attachment_count > 0 {
        let attachment_copy = if show_append {
            format!(
                "첨부 파일 {}개는 이어 붙이기·덮어쓰기·되돌리기 모두에서 그대로 유지돼요.",
                pending.attachment_count
            )
        } else {
            format!(
                "첨부 파일 {}개는 초안 채우기·되돌리기 모두에서 그대로 유지돼요.",
                pending.attachment_count
            )
        };
        dialog = dialog.child(
            div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_border)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(badge_fg)
                .child(attachment_copy),
        );
    }

    let mut actions = div()
        .w_full()
        .pt(px(space::S1U))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(space::S2U))
        .child(
            render_secondary_button("starter-draft-cancel", "취소", palette)
                .track_focus(&action_focus[0])
                .focus(|s| s.border_color(rgb(palette.ring)))
                .on_click(move |_, window, cx| cancel_on_click(window, cx)),
        );
    if show_append {
        actions = actions
            .child(
                render_secondary_button("starter-draft-overwrite", "덮어쓰기", palette)
                    .track_focus(&action_focus[1])
                    .focus(|s| s.border_color(rgb(palette.ring)))
                    .on_click(move |_, window, cx| overwrite_on_click(window, cx)),
            )
            .child(
                render_modal_primary_action("starter-draft-append", "이어 붙이기", palette)
                    .track_focus(&action_focus[2])
                    .on_click(move |_, window, cx| append_on_click(window, cx)),
            );
    } else {
        actions = actions.child(
            render_modal_primary_action("starter-draft-overwrite", "초안 채우기", palette)
                .track_focus(&action_focus[1])
                .on_click(move |_, window, cx| overwrite_on_click(window, cx)),
        );
    }
    dialog = dialog.child(actions);

    render_modal_scrim(palette, dialog)
}

#[cfg(test)]
mod tests {
    #[test]
    fn home_height_accounts_for_resume_undo_and_card_columns() {
        let narrow = stacked_home_height(640., true, false);
        assert!(narrow > 387. && narrow <= 427.);
        assert!(stacked_home_height(640., false, false) < narrow);
        assert!(stacked_home_height(640., true, true) > narrow);
        assert!(stacked_home_height(900., true, false) > 313.);
        assert!(stacked_home_height(900., true, false) < narrow);
        assert!(stacked_home_height(1280., true, false) <= 473.);
        for width in [640., 900., 1280.] {
            let roomy = stacked_project_height(width, true, false);
            let condensed = condensed_starter_height(width, true, false);
            let density = |height, login_banner| {
                StarterSpace {
                    width,
                    height,
                    login_banner,
                }
                .density(roomy, true, false)
            };
            assert!(condensed < roomy);
            assert_eq!(density(0., true), StarterDensity::Roomy);
            assert_eq!(density(roomy, true), StarterDensity::Roomy);
            assert_eq!(density(roomy - 1., true), StarterDensity::Condensed);
            assert_eq!(density(condensed - 1., true), StarterDensity::Tight);
            assert_eq!(density(condensed - 1., false), StarterDensity::Condensed);
        }
    }

    #[test]
    fn scope_confirmation_and_parked_drafts_respect_their_owner() {
        let account_a = DraftConnectionScope::Bound(Arc::from("s#acct:a"));
        let account_b = DraftConnectionScope::Bound(Arc::from("s#acct:b"));
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut files = Vec::new();
        store.on_connection_scope_changed(account_a.clone(), &mut composer, &mut files);
        assert!(store.on_connection_scope_changed(
            DraftConnectionScope::Pending(2),
            &mut composer,
            &mut files
        ));
        store.confirm_connection_scope();
        assert!(store.is_awaiting_scope_confirmation());
        store.on_connection_scope_changed(account_b.clone(), &mut composer, &mut files);
        store.confirm_connection_scope();
        assert!(!store.is_awaiting_scope_confirmation());

        let bot_a = ScopedDraftOwnerKey::new(account_a, None, DraftTargetKey::Bot("bot".into()));
        assert!(store.restore_if_absent(bot_a.clone(), "실패한 A 전송".into(), Vec::new()));
        assert!(!store.restore_if_absent(bot_a.clone(), "덮어쓰기".into(), Vec::new()));
        assert!(!store.restore_if_absent(
            ScopedDraftOwnerKey::new(account_b, None, DraftTargetKey::Bot("bot".into())),
            String::new(),
            Vec::new()
        ));
    }

    #[test]
    fn unverified_connection_hides_previous_scope_until_the_new_scope_binds() {
        let s1 = DraftConnectionScope::Bound(Arc::from("server-1#acct:aaa"));
        let s2 = DraftConnectionScope::Bound(Arc::from("server-2#acct:bbb"));
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        assert!(!store.on_connection_scope_changed(
            DraftConnectionScope::Pending(1),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(store.current_scope(), &DraftConnectionScope::InitialUnbound);
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        let s1_sess = ScopedDraftOwnerKey::new(
            s1.clone(),
            Some("proj-1".to_string()),
            DraftTargetKey::Session("sess-a".to_string()),
        );
        assert!(store.transfer_scoped_owner(
            s1_sess.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "first account draft");
        attachments.push(sample_attachment("first.txt"));

        assert!(store.on_connection_scope_changed(
            DraftConnectionScope::Pending(2),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        assert!(store.is_awaiting_scope_confirmation());
        assert!(!store.on_connection_scope_changed(
            DraftConnectionScope::Pending(2),
            &mut composer,
            &mut attachments,
        ));

        assert!(store.on_connection_scope_changed(s2.clone(), &mut composer, &mut attachments));
        store.confirm_connection_scope();
        let s2_sess = ScopedDraftOwnerKey::new(
            s2,
            Some("proj-1".to_string()),
            DraftTargetKey::Session("sess-a".to_string()),
        );
        store.transfer_scoped_owner(
            s2_sess,
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut attachments,
        );
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        assert!(store.on_connection_scope_changed(s1, &mut composer, &mut attachments));
        store.confirm_connection_scope();
        assert!(store.transfer_scoped_owner(
            s1_sess,
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "first account draft");
        assert_eq!(attachments.len(), 1);
    }

    #[test]
    fn focus_thread_keeps_projectless_or_foreign_session_out_of_active_project() {
        use super::FocusThreadTarget as T;
        let r = super::resolve_focus_thread_target;
        assert_eq!(r(None, Some("s"), Some("o"), None, Some(None)), T::Home);
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(None)),
            T::Home
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(Some("q"))),
            T::Home
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, Some(Some("p"))),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), None, None),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("o"), Some("o"), None, Some(None)),
            T::Project {
                reload_orchestrator: true
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), Some("p"), Some(None)),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), Some("o"), Some("q"), Some(None)),
            T::Project {
                reload_orchestrator: true
            }
        );
    }

    #[test]
    fn focus_thread_reloads_only_when_no_thread_is_loaded_or_orchestrator_is_active() {
        use super::FocusThreadTarget as T;
        let r = super::resolve_focus_thread_target;
        assert_eq!(
            r(Some("p"), None, None, None, None),
            T::Project {
                reload_orchestrator: true
            }
        );
        assert_eq!(
            r(Some("p"), None, Some("o"), None, None),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), None, None, Some(Some("p"))),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(
            r(Some("p"), Some("s"), None, None, Some(Some("q"))),
            T::Home
        );
        assert_eq!(
            r(Some("p"), None, None, Some("p"), None),
            T::Project {
                reload_orchestrator: false
            }
        );
        assert_eq!(r(None, None, None, None, None), T::Home);
    }

    fn keystroke(key: &str, edit: impl FnOnce(&mut gpui::Modifiers)) -> gpui::Keystroke {
        let mut modifiers = gpui::Modifiers::default();
        edit(&mut modifiers);
        gpui::Keystroke {
            modifiers,
            key: key.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn draft_protection_traps_only_plain_and_shift_tab() {
        let step = super::draft_protection_tab_step;
        let tab = keystroke("tab", |_| {});
        assert_eq!(step(&tab, None, 3), Some(0));
        assert_eq!(step(&tab, Some(0), 3), Some(1));
        assert_eq!(step(&tab, Some(2), 3), Some(0));
        assert_eq!(step(&tab, Some(1), 2), Some(0));

        let back = keystroke("tab", |m| m.shift = true);
        assert_eq!(step(&back, None, 3), Some(2));
        assert_eq!(step(&back, Some(0), 3), Some(2));
        assert_eq!(step(&back, Some(1), 2), Some(0));

        for modified in [
            keystroke("tab", |m| m.platform = true),
            keystroke("tab", |m| m.control = true),
            keystroke("tab", |m| m.alt = true),
            keystroke("tab", |m| m.function = true),
            keystroke("tab", |m| {
                m.shift = true;
                m.platform = true;
            }),
            keystroke("tab", |m| {
                m.shift = true;
                m.control = true;
            }),
        ] {
            assert_eq!(step(&modified, Some(0), 3), None);
        }
        assert_eq!(step(&keystroke("enter", |_| {}), Some(0), 3), None);
        assert_eq!(step(&tab, None, 0), None);
    }

    #[test]
    fn modal_primary_actions_add_focus_border_without_changing_outer_geometry() {
        let frame = super::MODAL_PRIMARY_ACTION_BOX;
        assert!(frame.border_width > 0.0);
        assert_eq!(frame.padding_x + frame.border_width, space::S3_5U);
        assert_eq!(frame.padding_y + frame.border_width, space::S1_5U);
        assert!(frame.padding_x > 0.0 && frame.padding_y > 0.0);
    }

    use std::path::PathBuf;

    use crate::composer::{ComposerAttachment, ComposerAttachmentKind, ComposerBuffer};

    use super::*;

    fn sample_attachment(name: &str) -> ComposerAttachment {
        ComposerAttachment {
            path: PathBuf::from(format!("/tmp/{name}")),
            name: name.to_string(),
            size_bytes: 128,
            kind: ComposerAttachmentKind::File,
            media_type: "text/plain".to_string(),
        }
    }

    #[test]
    fn starter_tap_on_empty_composer_fills_draft_only_without_sending() {
        let mut composer = ComposerBuffer::new();
        let attachments: Vec<ComposerAttachment> = Vec::new();
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );

        assert_eq!(outcome, StarterTapOutcome::AppliedDirectly);
        assert_eq!(
            composer.text(),
            "금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘."
        );
        assert_eq!(composer.cursor_utf8(), composer.text().len());
        assert!(undo_slot.is_some());
    }

    #[test]
    fn home_surface_shows_undo_for_regular_session_owner_and_never_for_foreign_kinds() {
        let mut composer = ComposerBuffer::new();
        let mut undo_slot = None;
        let owner = resolve_thread_draft_owner(false, None, Some("sess-a"), Some("orch"), false);
        assert_eq!(owner, DraftTargetKey::Session("sess-a".into()));

        let outcome = handle_starter_tap(
            owner.clone(),
            &home_starter_cards()[0],
            &mut composer,
            &[],
            &mut undo_slot,
        );
        assert_eq!(outcome, StarterTapOutcome::AppliedDirectly);
        let snapshot = undo_slot.as_ref().expect("session undo snapshot");
        assert!(snapshot.matches_current_draft(&owner, composer.text(), &[]));
        assert_eq!(
            home_surface_undo_snapshot(undo_slot.as_ref(), &owner).map(|s| &s.target),
            Some(&owner)
        );

        let home_owner = resolve_thread_draft_owner(false, None, Some("orch"), Some("orch"), false);
        assert_eq!(home_owner, DraftTargetKey::Home);
        let mut home_snapshot = snapshot.clone();
        home_snapshot.target = home_owner.clone();
        assert_eq!(
            home_surface_undo_snapshot(Some(&home_snapshot), &home_owner).map(|s| &s.target),
            Some(&DraftTargetKey::Home)
        );

        for foreign in [
            DraftTargetKey::Project("proj-a".into()),
            DraftTargetKey::Bot("bot-a".into()),
            DraftTargetKey::Room("room-a".into()),
        ] {
            let mut foreign_snapshot = snapshot.clone();
            foreign_snapshot.target = foreign.clone();
            assert_eq!(
                home_surface_undo_snapshot(Some(&foreign_snapshot), &foreign),
                None
            );
            assert_eq!(
                home_surface_undo_snapshot(Some(&foreign_snapshot), &owner),
                None
            );
        }
        assert_eq!(home_surface_undo_snapshot(None, &owner), None);

        assert!(undo_last_starter_apply(
            &owner,
            &mut composer,
            &[],
            &mut undo_slot,
        ));
        assert_eq!(composer.text(), "");
        assert_eq!(home_surface_undo_snapshot(undo_slot.as_ref(), &owner), None);
    }

    #[test]
    fn home_surface_undo_requires_exact_active_target_even_when_draft_matches() {
        let session_a = DraftTargetKey::Session("sess-a".into());
        let session_b = DraftTargetKey::Session("sess-b".into());
        let attachments = vec![sample_attachment("att-1")];
        let mut composer = ComposerBuffer::new();
        let mut undo_slot = None;

        let outcome = handle_starter_tap(
            session_a.clone(),
            &home_starter_cards()[0],
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm for attachment-only draft, got {other:?}"),
        };
        assert_eq!(pending.target, session_a);
        assert!(pending.existing_text_empty);
        assert_eq!(pending.attachment_count, 1);
        assert!(undo_slot.is_none());

        let mut pending_slot = Some(pending.clone());
        assert_eq!(
            resolve_pending_starter_slot(
                &mut pending_slot,
                &session_a,
                Some(StarterResolutionMode::Overwrite),
                &mut composer,
                &attachments,
                &mut undo_slot,
            ),
            StarterModalResolveOutcome::Applied
        );
        assert!(pending_slot.is_none());
        assert_eq!(composer.text(), pending.prompt);
        assert_eq!(attachments.len(), 1);
        let snapshot = undo_slot.as_ref().expect("session a undo snapshot");
        assert_eq!(snapshot.target, session_a);
        assert_eq!(snapshot.previous_attachment_count, 1);
        assert_eq!(
            snapshot.applied_attachment_ids,
            attachment_fingerprints(&attachments)
        );
        assert!(snapshot.matches_current_draft(&session_a, composer.text(), &attachments));
        assert!(!snapshot.matches_current_draft(&session_b, composer.text(), &attachments));

        assert_eq!(
            home_surface_undo_snapshot(Some(snapshot), &session_a).map(|s| &s.target),
            Some(&session_a)
        );
        assert_eq!(home_surface_undo_snapshot(Some(snapshot), &session_b), None);
        assert_eq!(
            home_surface_undo_snapshot(Some(snapshot), &DraftTargetKey::Home),
            None
        );

        let mut home_snapshot = snapshot.clone();
        home_snapshot.target = DraftTargetKey::Home;
        assert!(home_snapshot.matches_current_draft(
            &DraftTargetKey::Home,
            composer.text(),
            &attachments
        ));
        assert_eq!(
            home_surface_undo_snapshot(Some(&home_snapshot), &DraftTargetKey::Home)
                .map(|s| &s.target),
            Some(&DraftTargetKey::Home)
        );
        assert_eq!(
            home_surface_undo_snapshot(Some(&home_snapshot), &session_a),
            None
        );
    }

    #[test]
    fn project_surface_undo_requires_exact_owner() {
        let snapshot = DraftUndoSnapshot {
            target: DraftTargetKey::Session("sess-a".into()),
            previous_text: String::new(),
            previous_cursor_utf8: 0,
            previous_attachment_count: 0,
            applied_text: "예시".into(),
            applied_attachment_ids: Vec::new(),
            applied_starter_title: "순서 정하기",
        };
        let same = DraftTargetKey::Session("sess-a".into());
        assert!(project_surface_undo_snapshot(Some(&snapshot), &same).is_some());
        for other in [
            DraftTargetKey::Session("sess-b".into()),
            DraftTargetKey::Project("proj-a".into()),
            DraftTargetKey::Home,
        ] {
            assert!(project_surface_undo_snapshot(Some(&snapshot), &other).is_none());
        }
    }

    #[test]
    fn resume_rows_are_keyboard_focusable_like_starter_cards() {
        assert_eq!(HOME_RESUME_ROW.id, "home-starter-resume-row");
        assert_eq!(
            PROJECT_PROBLEM_SESSION_ROW.id,
            "project-starter-problem-session-row"
        );
        for spec in [HOME_RESUME_ROW, PROJECT_PROBLEM_SESSION_ROW] {
            assert!(spec.tab_index >= 0);
            assert!(
                home_starter_cards()
                    .iter()
                    .chain(project_neutral_starter_cards().iter())
                    .all(|card| card.id != spec.id)
            );
        }
        assert_ne!(HOME_RESUME_ROW.id, PROJECT_PROBLEM_SESSION_ROW.id);
    }

    #[test]
    fn project_resume_starter_opens_picker_without_mutating_draft() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "기존 메모");
        let attachments = vec![sample_attachment("memo.txt")];
        let mut undo_slot = None;
        let resume_starter = &home_starter_cards()[2];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            resume_starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );

        assert_eq!(outcome, StarterTapOutcome::OpenProjectPicker);
        assert_eq!(composer.text(), "기존 메모");
        assert_eq!(attachments.len(), 1);
        assert!(undo_slot.is_none());
    }

    #[test]
    fn append_preserves_leading_trailing_whitespace_newlines_and_sets_cursor_end() {
        let mut composer = ComposerBuffer::new();
        let existing = "  첫 줄 메모\n둘째 줄   ";
        composer.replace_text_in_range(None, existing);
        composer.set_cursor_utf8(2);
        let attachments = vec![sample_attachment("note.txt"), sample_attachment("plan.md")];
        let mut undo_slot = None;
        let starter = &home_starter_cards()[1];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert_eq!(pending.attachment_count, 2);
        assert_eq!(pending.existing_draft_preview, existing);

        let applied = resolve_pending_starter(
            &pending,
            StarterResolutionMode::Append,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(applied);
        let expected = format!("{existing}\n{}", pending.prompt);
        assert_eq!(composer.text(), expected);
        assert_eq!(composer.cursor_utf8(), expected.len());
        assert_eq!(attachments.len(), 2);

        let undone = undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(undone);
        assert_eq!(composer.text(), existing);
        assert_eq!(composer.cursor_utf8(), 2);
        assert_eq!(attachments.len(), 2);
    }

    #[test]
    fn overwrite_and_undo_preserve_attachments_even_when_text_was_empty() {
        let mut composer = ComposerBuffer::new();
        let attachments = vec![sample_attachment("draft.pdf")];
        let mut undo_slot = None;
        let starter = &project_neutral_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Project("proj-1".to_string()),
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm for attachment-only draft, got {other:?}"),
        };
        assert!(pending.existing_text_empty);
        assert!(!should_show_append_action(&pending));
        assert_eq!(pending.attachment_count, 1);

        let applied = resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(applied);
        assert_eq!(composer.text(), pending.prompt);
        assert_eq!(composer.cursor_utf8(), pending.prompt.len());
        assert_eq!(attachments.len(), 1);

        let wrong_target_undo = undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(!wrong_target_undo);

        let undone = undo_last_starter_apply(
            &DraftTargetKey::Project("proj-1".to_string()),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert!(undone);
        assert_eq!(composer.text(), "");
        assert_eq!(attachments.len(), 1);
    }

    #[test]
    fn ime_composition_blocks_starter_tap_resolve_undo_and_target_switch() {
        let mut composer = ComposerBuffer::new();
        composer.replace_and_mark_text_in_range(None, "한", None);
        assert!(composer.is_composing());
        let mut attachments = vec![sample_attachment("hangul.txt")];
        let mut undo_slot = Some(DraftUndoSnapshot {
            target: DraftTargetKey::Home,
            previous_text: "이전".to_string(),
            previous_cursor_utf8: 0,
            previous_attachment_count: 1,
            applied_text: "한".to_string(),
            applied_attachment_ids: attachment_fingerprints(&attachments),
            applied_starter_title: "글 다듬기",
        });

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            &home_starter_cards()[0],
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(outcome, StarterTapOutcome::BlockedByImeComposition);
        assert_eq!(composer.text(), "한");

        let picker_outcome = handle_starter_tap(
            DraftTargetKey::Home,
            &home_starter_cards()[2],
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(picker_outcome, StarterTapOutcome::BlockedByImeComposition);

        let pending = PendingStarterPrompt {
            target: DraftTargetKey::Home,
            starter_title: "글 다듬기",
            prompt: "금요일 오후 3시로 회의가 바뀌었어. 팀에 보낼 공지로 다듬어 줘.",
            existing_draft_preview: "한".to_string(),
            existing_text_empty: false,
            attachment_count: 1,
        };
        assert!(!resolve_pending_starter(
            &pending,
            StarterResolutionMode::Append,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        assert!(!undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));

        let mut store = IsolatedDraftStore::new();
        assert!(!store.switch_target(
            DraftTargetKey::Project("proj-2".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "한");
        assert!(composer.is_composing());
    }

    #[test]
    fn initial_home_draft_is_preserved_on_first_switch_without_prior_selection() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments = vec![sample_attachment("initial.txt")];
        composer.replace_text_in_range(None, "첫 홈 초안");

        assert!(store.switch_target(
            DraftTargetKey::Project("proj-first".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        assert!(store.switch_target(DraftTargetKey::Home, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "첫 홈 초안");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "initial.txt");
    }

    #[test]
    fn explicit_prefill_updates_active_target_without_corrupting_previous_target() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        composer.replace_text_in_range(None, "홈 기존 초안");

        assert!(store.prepare_prefill_target(
            DraftTargetKey::Project("proj-prefill".to_string()),
            &composer,
            &attachments,
        ));
        assert_eq!(
            store.active_target(),
            Some(&DraftTargetKey::Project("proj-prefill".to_string()))
        );
        set_composer_text_cursor_end(&mut composer, "명시적 프리필 문구");

        assert!(store.switch_target(DraftTargetKey::Home, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "홈 기존 초안");

        assert!(store.switch_target(
            DraftTargetKey::Project("proj-prefill".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "명시적 프리필 문구");
    }

    #[test]
    fn pending_starter_modal_rejects_target_mismatch_and_keeps_open_during_ime() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "기존 메모");
        let attachments: Vec<ComposerAttachment> = Vec::new();
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];
        let pending = match handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ) {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert!(should_show_append_action(&pending));

        let mut mismatch_slot = Some(pending.clone());
        let mismatch = resolve_pending_starter_slot(
            &mut mismatch_slot,
            &DraftTargetKey::Project("proj-other".to_string()),
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(
            mismatch,
            StarterModalResolveOutcome::DiscardedTargetMismatch
        );
        assert!(mismatch_slot.is_none());
        assert_eq!(composer.text(), "기존 메모");
        assert!(undo_slot.is_none());

        composer.replace_and_mark_text_in_range(None, "가", None);
        assert!(composer.is_composing());
        let mut ime_slot = Some(pending);
        let kept = resolve_pending_starter_slot(
            &mut ime_slot,
            &DraftTargetKey::Home,
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(kept, StarterModalResolveOutcome::KeptOpenForImeComposition);
        assert!(ime_slot.is_some());
        assert_eq!(composer.text(), "기존 메모가");

        composer.unmark_text();
        let applied = resolve_pending_starter_slot(
            &mut ime_slot,
            &DraftTargetKey::Home,
            Some(StarterResolutionMode::Append),
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        assert_eq!(applied, StarterModalResolveOutcome::Applied);
        assert!(ime_slot.is_none());
        assert!(composer.text().starts_with("기존 메모가\n"));
    }

    #[test]
    fn undo_never_clobbers_subsequent_user_text_or_attachment_edits() {
        let mut composer = ComposerBuffer::new();
        let mut attachments = vec![sample_attachment("a.txt")];
        let mut undo_slot = None;
        let starter = &home_starter_cards()[0];

        let outcome = handle_starter_tap(
            DraftTargetKey::Home,
            starter,
            &mut composer,
            &attachments,
            &mut undo_slot,
        );
        let pending = match outcome {
            StarterTapOutcome::NeedsProtectionConfirm(p) => p,
            other => panic!("expected protection confirm, got {other:?}"),
        };
        assert!(resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        let applied_text = composer.text().to_string();

        composer.replace_text_in_range(None, " 추가 수정");
        let edited_text = composer.text().to_string();
        assert_ne!(edited_text, applied_text);

        assert!(!undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        assert_eq!(composer.text(), edited_text);
        assert!(undo_slot.is_none());

        composer.clear();
        assert!(resolve_pending_starter(
            &pending,
            StarterResolutionMode::Overwrite,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        attachments.push(sample_attachment("b.txt"));
        assert!(!undo_last_starter_apply(
            &DraftTargetKey::Home,
            &mut composer,
            &attachments,
            &mut undo_slot,
        ));
        assert_eq!(composer.text(), pending.prompt);
        assert!(undo_slot.is_none());
    }

    #[test]
    fn isolated_draft_store_separates_home_projects_sessions_bots_and_rooms() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();

        assert!(store.switch_target(DraftTargetKey::Home, &mut composer, &mut attachments));
        composer.replace_text_in_range(None, "  홈 초안\n");
        attachments.push(sample_attachment("home.txt"));

        assert!(store.switch_target(
            DraftTargetKey::Project("p-alpha".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        composer.replace_text_in_range(None, "프로젝트 초안");

        assert!(store.switch_target(
            DraftTargetKey::Session("sess-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "세션 초안");

        assert!(store.switch_target(
            DraftTargetKey::Bot("bot-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "개인 봇 초안");

        assert!(store.switch_target(
            DraftTargetKey::Room("room-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "그룹 초안");

        assert!(store.switch_target(DraftTargetKey::Home, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "  홈 초안\n");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "home.txt");

        assert!(store.switch_target(
            DraftTargetKey::Project("p-alpha".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "프로젝트 초안");
        assert!(attachments.is_empty());

        assert!(store.switch_target(
            DraftTargetKey::Session("sess-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "세션 초안");

        assert!(store.switch_target(
            DraftTargetKey::Bot("bot-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "개인 봇 초안");

        assert!(store.switch_target(
            DraftTargetKey::Room("room-1".to_string()),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "그룹 초안");
    }

    #[test]
    fn switching_between_two_sessions_in_same_project_preserves_each_draft() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();

        let task_a = resolve_project_thread_target(Some("proj-same"), Some("sess-a"), None, false);
        let task_b = resolve_project_thread_target(Some("proj-same"), Some("sess-b"), None, false);
        let new_draft = resolve_project_thread_target(Some("proj-same"), None, None, true);
        assert_ne!(task_a, task_b);
        assert_ne!(task_a, new_draft);
        assert_ne!(task_b, new_draft);

        assert!(store.switch_target(task_a.clone(), &mut composer, &mut attachments));
        composer.replace_text_in_range(None, "첫 번째 작업 초안");
        attachments.push(sample_attachment("task-a.txt"));

        assert!(store.switch_target(task_b.clone(), &mut composer, &mut attachments));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        composer.replace_text_in_range(None, "두 번째 작업 초안");

        assert!(store.switch_target(new_draft.clone(), &mut composer, &mut attachments));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "같은 프로젝트 새 작업 초안");

        assert!(store.switch_target(task_a, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "첫 번째 작업 초안");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "task-a.txt");

        assert!(store.switch_target(task_b, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "두 번째 작업 초안");
        assert!(attachments.is_empty());

        assert!(store.switch_target(new_draft, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "같은 프로젝트 새 작업 초안");
    }

    #[test]
    fn thread_draft_owner_follows_loaded_session_across_home_and_project_modes() {
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), None, None, false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(false, None, Some("orch"), Some("orch"), false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), Some("sess-a"), Some("orch"), false),
            DraftTargetKey::Session("sess-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), Some("orch"), Some("orch"), false),
            DraftTargetKey::Home
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), Some("sess-a"), Some("orch"), false),
            DraftTargetKey::Session("sess-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(true, Some("proj-a"), None, Some("orch"), false),
            DraftTargetKey::Project("proj-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(false, Some("proj-a"), None, Some("orch"), true),
            DraftTargetKey::Project("proj-a".to_string())
        );
        assert_eq!(
            resolve_thread_draft_owner(false, None, None, Some("orch"), true),
            DraftTargetKey::Home
        );
    }

    #[test]
    fn home_shortcut_with_project_session_loaded_keeps_session_draft_out_of_home() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();

        let session_a =
            resolve_thread_draft_owner(true, Some("proj-a"), Some("sess-a"), Some("orch"), false);
        assert!(store.switch_target(session_a.clone(), &mut composer, &mut attachments));
        composer.replace_text_in_range(None, "세션 A 초안");
        attachments.push(sample_attachment("sess-a.txt"));

        let owner_after_home_shortcut =
            resolve_thread_draft_owner(false, Some("proj-a"), Some("sess-a"), Some("orch"), false);
        assert_eq!(owner_after_home_shortcut, session_a);
        store.save_current(owner_after_home_shortcut, &composer, &attachments);

        let home = resolve_thread_draft_owner(false, None, Some("orch"), Some("orch"), false);
        assert!(store.restore_target(home, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        assert!(store.restore_target(session_a, &mut composer, &mut attachments));
        assert_eq!(composer.text(), "세션 A 초안");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "sess-a.txt");
    }

    #[test]
    fn first_bot_switch_after_entering_bots_without_selection_keeps_preselected_bot_draft() {
        let mut bots = IsolatedDraftStore::empty();
        let mut composer = ComposerBuffer::new();
        let mut no_attachments: Vec<ComposerAttachment> = Vec::new();
        composer.replace_text_in_range(None, "미리 선택된 봇 초안");

        assert!(bots.switch_target_from(
            Some(DraftTargetKey::Bot("bot-x".to_string())),
            DraftTargetKey::Bot("bot-y".to_string()),
            &mut composer,
            &mut no_attachments,
        ));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "두 번째 봇 초안");

        assert!(bots.switch_target_from(
            Some(DraftTargetKey::Bot("bot-y".to_string())),
            DraftTargetKey::Bot("bot-x".to_string()),
            &mut composer,
            &mut no_attachments,
        ));
        assert_eq!(composer.text(), "미리 선택된 봇 초안");

        assert!(bots.switch_target_from(
            Some(DraftTargetKey::Bot("bot-x".to_string())),
            DraftTargetKey::Bot("bot-y".to_string()),
            &mut composer,
            &mut no_attachments,
        ));
        assert_eq!(composer.text(), "두 번째 봇 초안");
    }

    #[test]
    fn initial_home_to_bot_to_home_keeps_thread_and_bot_drafts_in_separate_stores() {
        let mut thread = IsolatedDraftStore::new();
        let mut bots = IsolatedDraftStore::empty();
        let mut thread_composer = ComposerBuffer::new();
        let mut thread_attachments = vec![sample_attachment("home.txt")];
        let mut bot_composer = ComposerBuffer::new();
        let mut no_attachments: Vec<ComposerAttachment> = Vec::new();
        thread_composer.replace_text_in_range(None, "최초 홈 초안");

        let home_owner = resolve_thread_draft_owner(false, None, None, None, false);
        thread.save_current(home_owner, &thread_composer, &thread_attachments);
        assert!(bots.switch_target_from(
            None,
            DraftTargetKey::Bot("bot-x".to_string()),
            &mut bot_composer,
            &mut no_attachments,
        ));
        bot_composer.replace_text_in_range(None, "봇 초안");

        let fallback = thread.active_target().cloned().expect("thread owner");
        assert_eq!(fallback, DraftTargetKey::Home);
        thread.save_current(fallback, &thread_composer, &thread_attachments);
        bots.save_current(
            DraftTargetKey::Bot("bot-x".to_string()),
            &bot_composer,
            &no_attachments,
        );
        assert!(thread.restore_target(
            DraftTargetKey::Home,
            &mut thread_composer,
            &mut thread_attachments,
        ));
        assert_eq!(thread_composer.text(), "최초 홈 초안");
        assert_eq!(thread_attachments.len(), 1);
        assert_eq!(thread_attachments[0].name, "home.txt");
        assert_eq!(bot_composer.text(), "봇 초안");
    }

    fn origin(server: &str, chat: Chat) -> Origin {
        Origin {
            server: Arc::from(server),
            chat,
        }
    }

    fn existing(sid: &str) -> Chat {
        Chat::Existing(Arc::from(sid))
    }

    fn draft_of(text: &str, attachment: Option<&str>) -> IsolatedComposerDraft {
        IsolatedComposerDraft {
            text: text.to_string(),
            cursor_utf8: text.len(),
            attachments: attachment.map(sample_attachment).into_iter().collect(),
        }
    }

    #[test]
    fn classify_pane_draft_change_separates_draft_session_and_server_swaps() {
        let fresh = origin("srv-a", Chat::New(1));
        let sess_a = origin("srv-a", existing("sess-a"));
        let other_server = origin("srv-b", existing("sess-a"));
        let outgoing = |_: &Origin| Some(draft_of("나가는 초안", None));

        assert_eq!(
            classify_pane_draft_change(None, Some(&sess_a), outgoing),
            PaneDraftChange::Unchanged
        );
        assert_eq!(
            classify_pane_draft_change(Some(&sess_a), Some(&sess_a), outgoing),
            PaneDraftChange::Unchanged
        );
        assert_eq!(
            classify_pane_draft_change(Some(&fresh), Some(&sess_a), outgoing),
            PaneDraftChange::FromDraft(Some(draft_of("나가는 초안", None)))
        );
        assert_eq!(
            classify_pane_draft_change(Some(&sess_a), Some(&fresh), outgoing),
            PaneDraftChange::FromSession(Some(draft_of("나가는 초안", None)))
        );
        assert_eq!(
            classify_pane_draft_change(Some(&sess_a), Some(&other_server), outgoing),
            PaneDraftChange::ServerChanged
        );
    }

    #[test]
    fn bypassed_session_change_keeps_each_session_draft_with_its_session() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        let sess_a = DraftTargetKey::Session("sess-a".to_string());
        let sess_n = DraftTargetKey::Session("sess-n".to_string());

        assert!(store.transfer_owner(
            sess_a.clone(),
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "세션 A 초안");
        attachments.push(sample_attachment("a.txt"));

        composer.clear();
        attachments.clear();
        composer.replace_text_in_range(None, "세션 N 이전 입력");
        assert!(store.transfer_owner(
            sess_n.clone(),
            PaneDraftChange::FromSession(Some(draft_of("세션 A 초안", Some("a.txt")))),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "세션 N 이전 입력");
        assert!(attachments.is_empty());

        composer.clear();
        assert!(store.transfer_owner(
            sess_a,
            PaneDraftChange::FromSession(Some(draft_of("세션 N 이전 입력", None))),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "세션 A 초안");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "a.txt");

        assert!(store.transfer_owner(
            sess_n,
            PaneDraftChange::FromSession(Some(draft_of("세션 A 초안", Some("a.txt")))),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "세션 N 이전 입력");
        assert!(attachments.is_empty());
    }

    #[test]
    fn late_orchestrator_attach_brings_home_draft_out_of_the_fresh_chat() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();

        assert!(store.transfer_owner(
            DraftTargetKey::Home,
            PaneDraftChange::FromDraft(Some(draft_of("연결 전 홈 초안", Some("home.txt")))),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "연결 전 홈 초안");
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].name, "home.txt");
        assert_eq!(store.active_target(), Some(&DraftTargetKey::Home));
    }

    #[test]
    fn fresh_home_conversation_and_server_change_do_not_carry_drafts() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();

        assert!(store.transfer_owner(
            DraftTargetKey::Home,
            PaneDraftChange::FromSession(Some(draft_of("이전 홈 대화 초안", None))),
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");

        let sess_a = DraftTargetKey::Session("sess-a".to_string());
        assert!(store.transfer_owner(
            sess_a.clone(),
            PaneDraftChange::ServerChanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert_eq!(store.active_target(), Some(&sess_a));

        assert!(store.transfer_owner(
            DraftTargetKey::Home,
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
    }

    #[test]
    fn bot_panel_reselection_moves_draft_and_attachments_with_their_owner() {
        let mut bots = IsolatedDraftStore::empty();
        let mut composer = ComposerBuffer::new();
        let mut attachments = vec![sample_attachment("bot-x.png")];
        composer.replace_text_in_range(None, "선택 전 입력");
        let bot_x = DraftTargetKey::Bot("bot-x".to_string());
        let room = DraftTargetKey::Room("room-1".to_string());

        assert!(bots.transfer_owner(
            bot_x.clone(),
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "선택 전 입력");
        assert_eq!(attachments.len(), 1);

        assert!(bots.transfer_owner(
            room.clone(),
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        composer.replace_text_in_range(None, "방 초안");

        assert!(bots.transfer_owner(
            bot_x,
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "선택 전 입력");
        assert_eq!(attachments[0].name, "bot-x.png");

        assert!(bots.transfer_owner(
            room,
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "방 초안");
        assert!(attachments.is_empty());
    }

    #[test]
    fn checkpointed_prefill_adopt_keeps_previous_owner_draft_and_new_prefill() {
        for change in [
            PaneDraftChange::Unchanged,
            PaneDraftChange::FromDraft(None),
            PaneDraftChange::BetweenNewDrafts(Some(draft_of("시작 문구", None))),
            PaneDraftChange::FromSession(None),
        ] {
            let mut store = IsolatedDraftStore::new();
            let mut composer = ComposerBuffer::new();
            let mut attachments = vec![sample_attachment("home.txt")];
            composer.replace_text_in_range(None, "홈 작성 중");
            let project = DraftTargetKey::Project("proj-a".to_string());

            store.checkpoint(&composer, &attachments);
            assert!(store.is_checkpointed());
            composer.clear();
            attachments.clear();
            composer.replace_text_in_range(None, "시작 문구");
            assert!(store.adopt_owner(project.clone(), change, &mut composer, &mut attachments,));
            assert!(!store.is_checkpointed());
            assert_eq!(composer.text(), "시작 문구");

            assert!(store.transfer_owner(
                DraftTargetKey::Home,
                PaneDraftChange::Unchanged,
                &mut composer,
                &mut attachments,
            ));
            assert_eq!(composer.text(), "홈 작성 중");
            assert_eq!(attachments[0].name, "home.txt");

            assert!(store.transfer_owner(
                project,
                PaneDraftChange::Unchanged,
                &mut composer,
                &mut attachments,
            ));
            assert_eq!(composer.text(), "시작 문구");
        }
    }

    #[test]
    fn owner_transfer_waits_while_ime_is_composing() {
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        composer.replace_and_mark_text_in_range(None, "한", None);
        assert!(composer.is_composing());

        assert!(!store.transfer_owner(
            DraftTargetKey::Session("sess-a".to_string()),
            PaneDraftChange::Unchanged,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(store.active_target(), Some(&DraftTargetKey::Home));
        assert_eq!(composer.text(), "한");
    }

    #[test]
    fn responsive_grid_matches_d_option_threshold() {
        assert_eq!(
            resolve_starter_grid_layout(1440.0),
            StarterGridLayout::ThreeColumn
        );
        assert_eq!(
            resolve_starter_grid_layout(700.0),
            StarterGridLayout::ThreeColumn
        );
        assert_eq!(
            resolve_starter_grid_layout(699.0),
            StarterGridLayout::SingleColumn
        );
    }

    #[test]
    fn draft_starter_arrows_point_north_east_and_resume_keeps_chevron() {
        let north_east = StarterTrailingGlyph {
            icon: IconName::ArrowUp,
            rotation: radians(std::f32::consts::FRAC_PI_4),
        };
        let chevron = StarterTrailingGlyph {
            icon: IconName::ChevronRight,
            rotation: radians(0.),
        };
        let glyphs = |cards: &[StarterCardSpec; 3]| {
            cards
                .iter()
                .map(|c| starter_trailing_glyph(c.action))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            glyphs(home_starter_cards()),
            vec![north_east, north_east, chevron]
        );
        assert_eq!(glyphs(project_neutral_starter_cards()), vec![north_east; 3]);
        let up = gpui::point(0., -1.);
        let turned = gpui::point(
            up.x * north_east.rotation.0.cos() - up.y * north_east.rotation.0.sin(),
            up.x * north_east.rotation.0.sin() + up.y * north_east.rotation.0.cos(),
        );
        assert!(turned.x > 0. && turned.y < 0. && (turned.x + turned.y).abs() < 1e-6);
    }

    #[test]
    fn project_neutral_starters_do_not_depend_on_project_name_classification() {
        let cards = project_neutral_starter_cards();
        assert_eq!(cards.len(), 3);
        for card in cards {
            assert!(!card.title.contains("PR"));
            assert!(!card.title.contains("코드"));
            assert!(!card.title.contains("낭독회"));
            assert!(!card.title.contains("산책"));
        }
        let preview = format_draft_preview(&"가".repeat(150), DRAFT_PREVIEW_MAX_CHARS);
        assert_eq!(preview.chars().count(), DRAFT_PREVIEW_MAX_CHARS + 1);
        assert!(preview.ends_with('…'));
    }

    #[test]
    fn same_server_reconnect_preserves_session_owner_without_migrating_to_home() {
        let s1 = DraftConnectionScope::Bound(Arc::from("server-1#acct:aaa"));
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        composer.replace_text_in_range(None, "홈 초안");
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        let sess_key = ScopedDraftOwnerKey::new(
            s1.clone(),
            Some("proj-1".to_string()),
            DraftTargetKey::Session("sess-a".to_string()),
        );
        assert!(store.transfer_scoped_owner(
            sess_key.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "세션 A 초안");
        assert!(!store.on_connection_scope_changed(
            DraftConnectionScope::Disconnected,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, " · 연결 대기 중 편집");
        attachments.push(sample_attachment("offline-note.txt"));
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        assert_eq!(store.active_owner(), Some(&sess_key));
        assert_eq!(composer.text(), "세션 A 초안 · 연결 대기 중 편집");
        assert_eq!(attachments[0].name, "offline-note.txt");

        let home_key = ScopedDraftOwnerKey::new(s1, None, DraftTargetKey::Home);
        assert!(store.transfer_scoped_owner(
            home_key,
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "홈 초안");
    }

    #[test]
    fn confirmed_connection_rejects_foreign_owner_without_touching_either_draft() {
        for other in ["s#acct:b", "other#acct:a"] {
            let first = DraftConnectionScope::Bound(Arc::from("s#acct:a"));
            let second = DraftConnectionScope::Bound(Arc::from(other));
            let mut store = IsolatedDraftStore::empty();
            let mut composer = ComposerBuffer::new();
            let mut files = Vec::new();
            store.on_connection_scope_changed(first.clone(), &mut composer, &mut files);
            let a = ScopedDraftOwnerKey::new(first.clone(), None, DraftTargetKey::Home);
            let b = ScopedDraftOwnerKey::new(second.clone(), None, DraftTargetKey::Home);
            assert!(store.transfer_scoped_owner(
                a.clone(),
                PaneDraftChange::Unchanged,
                false,
                &mut composer,
                &mut files
            ));
            composer.replace_text_in_range(None, "원본");
            files.push(sample_attachment("first.txt"));
            store.on_connection_scope_changed(second, &mut composer, &mut files);
            store.confirm_connection_scope();
            assert!(store.transfer_scoped_owner(
                b.clone(),
                PaneDraftChange::ServerChanged,
                false,
                &mut composer,
                &mut files
            ));
            composer.replace_text_in_range(None, "새 연결");
            files.push(sample_attachment("second.txt"));
            assert!(!store.transfer_scoped_owner(
                a.clone(),
                PaneDraftChange::Unchanged,
                true,
                &mut composer,
                &mut files
            ));
            assert!(!store.adopt_scoped_owner(
                a.clone(),
                PaneDraftChange::ServerChanged,
                &mut composer,
                &mut files
            ));
            assert_eq!(store.active_owner(), Some(&b));
            assert_eq!(composer.text(), "새 연결");
            assert_eq!(files[0].name, "second.txt");
            store.on_connection_scope_changed(first, &mut composer, &mut files);
            store.confirm_connection_scope();
            assert!(store.transfer_scoped_owner(
                a,
                PaneDraftChange::ServerChanged,
                false,
                &mut composer,
                &mut files
            ));
            assert_eq!(composer.text(), "원본");
            assert_eq!(files[0].name, "first.txt");
        }
    }

    #[test]
    fn pending_connection_during_prefill_preserves_checkpoint_text_and_files() {
        let scope = DraftConnectionScope::Bound(Arc::from("s#acct:a"));
        let mut store = IsolatedDraftStore::empty();
        let mut composer = ComposerBuffer::new();
        let mut files = Vec::new();
        store.on_connection_scope_changed(scope.clone(), &mut composer, &mut files);
        let key = ScopedDraftOwnerKey::new(scope.clone(), None, DraftTargetKey::Home);
        assert!(store.transfer_scoped_owner(
            key.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut files
        ));
        composer.replace_text_in_range(None, "저장한 초안");
        files.push(sample_attachment("draft.txt"));
        store.checkpoint(&composer, &files);
        composer.clear();
        composer.replace_text_in_range(None, "시작 문구");
        files.clear();
        store.on_connection_scope_changed(
            DraftConnectionScope::Pending(2),
            &mut composer,
            &mut files,
        );
        assert!(composer.text().is_empty());
        store.on_connection_scope_changed(scope, &mut composer, &mut files);
        store.confirm_connection_scope();
        assert!(store.transfer_scoped_owner(
            key,
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut files
        ));
        assert_eq!(composer.text(), "저장한 초안");
        assert_eq!(files[0].name, "draft.txt");
    }

    #[test]
    fn host_switch_clears_composer_blocks_unconfirmed_restore_and_isolates_by_scope() {
        let s1 = DraftConnectionScope::Bound(Arc::from("server-1#acct:aaa"));
        let s2 = DraftConnectionScope::Bound(Arc::from("server-2#acct:bbb"));
        let mut store = IsolatedDraftStore::new();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        let s1_sess = ScopedDraftOwnerKey::new(
            s1.clone(),
            Some("proj-1".to_string()),
            DraftTargetKey::Session("sess-a".to_string()),
        );
        assert!(store.transfer_scoped_owner(
            s1_sess.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "서버 1 비밀 초안");
        attachments.push(sample_attachment("s1.txt"));

        assert!(store.on_connection_scope_changed(s2.clone(), &mut composer, &mut attachments));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        assert!(store.is_awaiting_scope_confirmation());

        let s2_home = ScopedDraftOwnerKey::new(s2.clone(), None, DraftTargetKey::Home);
        assert!(!store.transfer_scoped_owner(
            s2_home.clone(),
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");

        store.confirm_connection_scope();
        assert!(store.transfer_scoped_owner(
            s2_home,
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        assert!(store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        store.confirm_connection_scope();
        assert!(store.transfer_scoped_owner(
            s1_sess,
            PaneDraftChange::ServerChanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "서버 1 비밀 초안");
        assert_eq!(attachments.len(), 1);
    }

    #[test]
    fn clear_active_owner_and_purge_discard_deleted_bot_draft_and_attachments() {
        let s1 = DraftConnectionScope::Bound(Arc::from("server-1#acct:aaa"));
        let mut store = IsolatedDraftStore::empty();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        let bot_a = ScopedDraftOwnerKey::new(s1.clone(), None, DraftTargetKey::Bot("bot-a".into()));
        let bot_b = ScopedDraftOwnerKey::new(s1, None, DraftTargetKey::Bot("bot-b".into()));

        assert!(store.transfer_scoped_owner(
            bot_a.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "삭제될 봇 A 초안");
        attachments.push(sample_attachment("bot-a.txt"));

        store.purge_target_in_current_scope(&DraftTargetKey::Bot("bot-a".into()));
        assert!(store.transfer_scoped_owner(
            bot_b,
            PaneDraftChange::Unchanged,
            true,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        composer.replace_text_in_range(None, "마지막 봇 B 초안");
        attachments.push(sample_attachment("bot-b.txt"));
        store.clear_active_owner(&mut composer, &mut attachments, true);
        assert_eq!(store.active_owner(), None);
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());

        assert!(store.transfer_scoped_owner(
            bot_a,
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
    }

    #[test]
    fn bot_a_to_room_to_bot_b_to_bot_a_and_inflight_next_draft_reconnect_stay_isolated() {
        let s1 = DraftConnectionScope::Bound(Arc::from("server-1#acct:aaa"));
        let mut store = IsolatedDraftStore::empty();
        let mut composer = ComposerBuffer::new();
        let mut attachments: Vec<ComposerAttachment> = Vec::new();
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));

        let bot_a = ScopedDraftOwnerKey::new(s1.clone(), None, DraftTargetKey::Bot("bot-a".into()));
        let bot_b = ScopedDraftOwnerKey::new(s1.clone(), None, DraftTargetKey::Bot("bot-b".into()));
        let room_r =
            ScopedDraftOwnerKey::new(s1.clone(), None, DraftTargetKey::Room("room-r".into()));

        assert!(store.transfer_scoped_owner(
            bot_a.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        composer.replace_text_in_range(None, "D_A");
        attachments.push(sample_attachment("a.txt"));

        assert!(store.transfer_scoped_owner(
            room_r.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        assert!(attachments.is_empty());
        composer.replace_text_in_range(None, "D_R");

        assert!(store.transfer_scoped_owner(
            bot_b.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "");
        composer.replace_text_in_range(None, "D_B");
        attachments.push(sample_attachment("b.txt"));

        assert!(store.transfer_scoped_owner(
            bot_a.clone(),
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "D_A");
        assert_eq!(attachments.len(), 1);

        composer.clear();
        composer.replace_text_in_range(None, "D_A_next_while_sending");
        assert!(!store.on_connection_scope_changed(s1.clone(), &mut composer, &mut attachments));
        assert_eq!(composer.text(), "D_A_next_while_sending");
        assert_eq!(attachments.len(), 1);

        assert!(store.transfer_scoped_owner(
            bot_b,
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "D_B");
        assert_eq!(attachments.len(), 1);

        assert!(store.transfer_scoped_owner(
            room_r,
            PaneDraftChange::Unchanged,
            false,
            &mut composer,
            &mut attachments,
        ));
        assert_eq!(composer.text(), "D_R");
        assert!(attachments.is_empty());
    }
}
