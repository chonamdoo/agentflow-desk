use serde::{Deserialize, Serialize};

use crate::checks::CiSnapshot;
pub use crate::events::{BoardRunCheck, BoardRunObs};
use crate::limits::{AutonomyMode, FactoryLimits};
use crate::regression::PostMergeRecord;
use crate::state::{
    HeldReason, ItemStage, ItemState, LocalDay, StageData, Timestamp, VerifySubstage,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbortCause {
    User,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopPhase {
    Stopped,
    Paused,
    Verifying,
    Building,
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    DailyBudget,
    DailyBudgetRequired,
    Failures,
    Regression,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    GlobalKillSwitch,
    ProjectKillSwitch,
    BootHold,
    Estop,
    Disabled,
    ManualOrAssisted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoopState {
    pub mode: AutonomyMode,
    pub enabled: bool,
    pub global_kill_switch: bool,
    pub project_kill_switch: bool,
    pub boot_hold: bool,
    pub estop: bool,
    pub paused_reason: Option<PauseReason>,
    pub current_day: LocalDay,
    pub spend_today_usd: f64,
    pub consecutive_failures: u32,
    pub active_builds: u32,
    pub open_prs: u32,
}

impl LoopState {
    pub fn gate_stop_reason(&self) -> Option<StopReason> {
        if self.boot_hold {
            return Some(StopReason::BootHold);
        }
        if self.estop {
            return Some(StopReason::Estop);
        }
        if !self.enabled {
            return Some(StopReason::Disabled);
        }
        if self.global_kill_switch {
            return Some(StopReason::GlobalKillSwitch);
        }
        if self.project_kill_switch {
            return Some(StopReason::ProjectKillSwitch);
        }
        if !self.mode.is_autonomous_factory() {
            return Some(StopReason::ManualOrAssisted);
        }
        None
    }

    pub fn effective_pause_reason(&self, limits: &FactoryLimits) -> Option<PauseReason> {
        if let Some(reason) = self.paused_reason {
            return Some(reason);
        }
        if !limits.has_valid_daily_budget() {
            return Some(PauseReason::DailyBudgetRequired);
        }
        if limits.is_daily_budget_exceeded(self.spend_today_usd) {
            return Some(PauseReason::DailyBudget);
        }
        if limits.consecutive_failure_limit > 0
            && self.consecutive_failures >= limits.consecutive_failure_limit
        {
            return Some(PauseReason::Failures);
        }
        None
    }

    pub fn compute_phase(&self, items: &[ItemState], limits: &FactoryLimits) -> LoopPhase {
        if self.gate_stop_reason().is_some() {
            return LoopPhase::Stopped;
        }
        if self.effective_pause_reason(limits).is_some() {
            return LoopPhase::Paused;
        }
        if items
            .iter()
            .any(|item| matches!(item.stage(), ItemStage::Verifying))
        {
            return LoopPhase::Verifying;
        }
        if items
            .iter()
            .any(|item| matches!(item.stage(), ItemStage::Building))
        {
            return LoopPhase::Building;
        }
        LoopPhase::Idle
    }

    pub fn roll_new_day(&self, new_day: LocalDay) -> Self {
        if self.current_day == new_day {
            return self.clone();
        }
        let mut next = self.clone();
        next.current_day = new_day;
        next.spend_today_usd = 0.0;
        if matches!(next.paused_reason, Some(PauseReason::DailyBudget)) {
            next.paused_reason = None;
        }
        next
    }

    pub fn apply_resume(&self) -> Self {
        let mut next = self.clone();
        next.consecutive_failures = 0;
        if matches!(
            next.paused_reason,
            Some(PauseReason::Failures | PauseReason::Regression)
        ) {
            next.paused_reason = None;
        }
        next
    }

    pub fn record_failure_outcome(&self, counts_as_failure: bool, limits: &FactoryLimits) -> Self {
        if !counts_as_failure {
            return self.clone();
        }
        let mut next = self.clone();
        next.consecutive_failures = next.consecutive_failures.saturating_add(1);
        if limits.consecutive_failure_limit > 0
            && next.consecutive_failures >= limits.consecutive_failure_limit
            && next.paused_reason != Some(PauseReason::Regression)
        {
            next.paused_reason = Some(PauseReason::Failures);
        }
        next
    }

    pub fn record_success_outcome(&self) -> Self {
        let mut next = self.clone();
        next.consecutive_failures = 0;
        next
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InboxKind {
    ReadyToMerge,
    Held { reason: HeldReason },
    LoopPaused { reason: PauseReason },
    SpecApproval,
    WorkerNotice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxPriority {
    Normal,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    AfStart {
        item_id: String,
        origin: String,
        request_id: String,
        title: String,
    },
    AfPublish {
        item_id: String,
        run: String,
    },
    AfAbort {
        item_id: String,
        run: String,
        cause: AbortCause,
    },
    RaiseInbox {
        item_id: String,
        kind: InboxKind,
        priority: InboxPriority,
    },
    ResolveInbox {
        item_id: String,
    },
    RequestSpec {
        item_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrObs {
    pub head_sha: String,
    pub closed: bool,
    pub merged: bool,
    pub ci: CiSnapshot,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Observations {
    pub now: Timestamp,
    pub board_run: Option<BoardRunObs>,
    pub pr_obs: Option<PrObs>,
    pub item_spend_usd: Option<f64>,
    pub open_inbox: Option<InboxKind>,
    #[serde(default)]
    pub own_open_previous_pr: bool,
}

impl Observations {
    pub fn board_run_check(&self) -> BoardRunCheck {
        BoardRunCheck::observed(self.board_run.clone())
    }
}

pub fn plan(
    item: &ItemState,
    loop_state: &LoopState,
    limits: &FactoryLimits,
    obs: &Observations,
) -> Vec<Effect> {
    if let Some(reason) = loop_state.gate_stop_reason() {
        return match reason {
            StopReason::GlobalKillSwitch | StopReason::ProjectKillSwitch => {
                plan_under_kill_switch(item, obs)
            }
            StopReason::BootHold
            | StopReason::Estop
            | StopReason::Disabled
            | StopReason::ManualOrAssisted => Vec::new(),
        };
    }

    let mut effects = Vec::new();
    match (&obs.open_inbox, desired_inbox(item)) {
        (Some(_), None) => {
            effects.push(Effect::ResolveInbox {
                item_id: item.id.clone(),
            });
        }
        (None, Some((kind, priority))) => {
            effects.push(Effect::RaiseInbox {
                item_id: item.id.clone(),
                kind,
                priority,
            });
        }
        (Some(open_kind), Some((kind, priority))) if *open_kind != kind => {
            effects.push(Effect::ResolveInbox {
                item_id: item.id.clone(),
            });
            effects.push(Effect::RaiseInbox {
                item_id: item.id.clone(),
                kind,
                priority,
            });
        }
        _ => {}
    }

    if item.is_terminal() {
        return effects;
    }

    match &item.data {
        StageData::Queued {
            request_id,
            resume_required,
        } => {
            if !*resume_required
                && can_start_queued_item(item, loop_state, limits, obs.own_open_previous_pr)
                && obs.board_run.is_none()
            {
                if limits.spec_approval && !item.is_spec_approved() {
                    effects.push(Effect::RequestSpec {
                        item_id: item.id.clone(),
                    });
                } else {
                    effects.push(Effect::AfStart {
                        item_id: item.id.clone(),
                        origin: item.origin(),
                        request_id: request_id.clone(),
                        title: item.issue.title.clone(),
                    });
                }
            }
        }
        StageData::Building {
            request_id,
            run: None,
        } => {
            if item.is_spec_changes_requested() {
                if limits.spec_approval
                    && obs.board_run.is_none()
                    && loop_state.effective_pause_reason(limits).is_none()
                {
                    effects.push(Effect::RequestSpec {
                        item_id: item.id.clone(),
                    });
                }
            } else if !item.is_spec_blocking_build()
                && obs.board_run.is_none()
                && can_recover_initiated_build(item, loop_state, limits, obs.own_open_previous_pr)
            {
                effects.push(Effect::AfStart {
                    item_id: item.id.clone(),
                    origin: item.origin(),
                    request_id: request_id.clone(),
                    title: item.issue.title.clone(),
                });
            }
        }
        StageData::Verifying {
            substage: VerifySubstage::Publish,
            run,
            ..
        } => {
            let pr_already_opened = obs
                .board_run
                .as_ref()
                .and_then(|board| board.pr_url.as_ref())
                .is_some();
            if !pr_already_opened {
                effects.push(Effect::AfPublish {
                    item_id: item.id.clone(),
                    run: run.clone(),
                });
            }
        }
        StageData::Building { run: Some(_), .. }
        | StageData::Verifying {
            substage: VerifySubstage::Gates | VerifySubstage::Ci,
            ..
        }
        | StageData::Ready { .. }
        | StageData::Held { .. }
        | StageData::Candidate
        | StageData::Ignored
        | StageData::Watching { .. }
        | StageData::Merged { .. }
        | StageData::Reverted { .. }
        | StageData::Rejected { .. }
        | StageData::Failed { .. } => {}
    }

    effects
}

pub fn desired_inbox(item: &ItemState) -> Option<(InboxKind, InboxPriority)> {
    if item.is_spec_pending() {
        return Some((InboxKind::SpecApproval, InboxPriority::Normal));
    }
    match &item.data {
        StageData::Ready { .. } => Some((InboxKind::ReadyToMerge, InboxPriority::Normal)),
        StageData::Held { reason, .. } => {
            let priority = if *reason == HeldReason::ItemBudget {
                InboxPriority::High
            } else {
                InboxPriority::Normal
            };
            Some((InboxKind::Held { reason: *reason }, priority))
        }
        StageData::Watching { .. }
            if item
                .post_merge
                .as_ref()
                .is_some_and(PostMergeRecord::is_revert_ready) =>
        {
            Some((InboxKind::ReadyToMerge, InboxPriority::Normal))
        }
        StageData::Watching { .. } if item.has_failed_after_merge() => Some((
            InboxKind::LoopPaused {
                reason: PauseReason::Regression,
            },
            InboxPriority::High,
        )),
        _ => None,
    }
}

fn plan_under_kill_switch(item: &ItemState, obs: &Observations) -> Vec<Effect> {
    if !item.is_unpublished_build() {
        return Vec::new();
    }
    let already_finished = obs
        .board_run
        .as_ref()
        .is_some_and(|board| !board.is_live() || board.pr_url.is_some());
    if already_finished {
        return Vec::new();
    }
    let Some(run_id) = item
        .live_build_run()
        .or_else(|| obs.board_run.as_ref().map(|b| b.run.as_str()))
    else {
        return Vec::new();
    };
    vec![Effect::AfAbort {
        item_id: item.id.clone(),
        run: run_id.to_string(),
        cause: AbortCause::User,
    }]
}

fn can_start_queued_item(
    item: &ItemState,
    loop_state: &LoopState,
    limits: &FactoryLimits,
    own_open_previous_pr: bool,
) -> bool {
    if loop_state.effective_pause_reason(limits).is_some() {
        return false;
    }
    if loop_state.active_builds >= limits.max_concurrent_builds {
        return false;
    }
    if !(item.is_revise_queued() && own_open_previous_pr)
        && loop_state.open_prs >= limits.max_open_prs
    {
        return false;
    }
    true
}

fn can_recover_initiated_build(
    item: &ItemState,
    loop_state: &LoopState,
    limits: &FactoryLimits,
    own_open_previous_pr: bool,
) -> bool {
    if loop_state.effective_pause_reason(limits).is_some() {
        return false;
    }
    let other_active_builds = loop_state.active_builds.saturating_sub(1);
    if other_active_builds >= limits.max_concurrent_builds {
        return false;
    }
    if !(item.is_revise_queued() && own_open_previous_pr)
        && loop_state.open_prs >= limits.max_open_prs
    {
        return false;
    }
    true
}
