use std::fmt;

use af_review_gate::manifest::DiffIntegrity;
use serde::{Deserialize, Serialize};

use crate::checks::is_transient_start_code;
use crate::limits::MAX_FACTORY_FIX_ATTEMPTS;
use crate::regression::{
    HealthProgress, HumanReason, PostMergeRecord, RevertCheck, WatchOutcome, WatchResult,
};
use crate::state::{
    GateReport, HeldPreviousStage, HeldReason, IssueRef, ItemStage, ItemState, PrRef,
    RejectedReason, ReviseFeedback, SpecApprovalRecord, SpecApprovalState, StageData, Timestamp,
    TrustKind, VerifySubstage, WorkType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunDesired {
    Live,
    Paused,
    Held,
    Aborted,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    None,
    Human,
    ProviderBackoff,
    Ci,
    Controller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunEndOutcome {
    Aborted,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiStatus {
    Pending,
    Green,
    NoneAfterGrace,
    Red,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardRunObs {
    pub run: String,
    pub desired: RunDesired,
    pub waiting: WaitingKind,
    pub done_sha: Option<String>,
    pub pr_url: Option<String>,
    pub pr_merged: bool,
}

impl BoardRunObs {
    pub fn is_live(&self) -> bool {
        matches!(
            self.desired,
            RunDesired::Live | RunDesired::Paused | RunDesired::Held
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BoardRunCheck {
    #[default]
    Unchecked,
    Observed {
        board_run: Option<BoardRunObs>,
    },
}

impl BoardRunCheck {
    pub fn observed(board_run: Option<BoardRunObs>) -> Self {
        Self::Observed { board_run }
    }

    pub fn confirmed_no_live_run(&self) -> bool {
        match self {
            Self::Unchecked => false,
            Self::Observed { board_run: None } => true,
            Self::Observed {
                board_run: Some(board),
            } => !board.is_live(),
        }
    }

    pub fn live_run_id(&self) -> Option<&str> {
        match self {
            Self::Observed {
                board_run: Some(board),
            } if board.is_live() => Some(board.run.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecDecision {
    Approve,
    ChangesRequested,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemEvent {
    IssueSeen {
        trusted: bool,
        work_type: WorkType,
        request_id: Option<String>,
    },
    Admitted {
        by: String,
        work_type: WorkType,
        request_id: String,
    },
    ProviderSelected {
        provider: String,
    },
    StartInitiated,
    StartAccepted {
        run: String,
    },
    StartDeferred {
        code: String,
    },
    StartRefused {
        code: String,
    },
    RunObserved {
        desired: RunDesired,
        waiting: WaitingKind,
    },
    RunDone {
        sha: String,
    },
    RunEnded {
        outcome: RunEndOutcome,
        code: Option<String>,
    },
    Published {
        pr: PrRef,
    },
    PublishFailed,
    GatesEvaluated {
        report: GateReport,
        at: Timestamp,
    },
    CiObserved {
        status: CiStatus,
    },
    HeadMoved {
        sha: String,
    },
    MergedObserved {
        sha: String,
        #[serde(default)]
        watch_main_ci: bool,
        at: Timestamp,
    },
    WatchStarted {
        until: Timestamp,
        #[serde(default)]
        pr: Option<PrRef>,
    },
    HealthChecked {
        url: String,
        #[serde(default)]
        status: Option<u16>,
        at: Timestamp,
    },
    WatchDecided {
        outcome: WatchOutcome,
        resume_seq: u64,
    },
    WatchNeedsHuman {
        reason: HumanReason,
    },
    RevertIntended,
    RevertCalled,
    RevertNotCreated {
        reason: HumanReason,
    },
    RevertLookupMissed,
    RevertLinked {
        number: u64,
        url: String,
    },
    RevertCompared {
        check: RevertCheck,
        #[serde(default)]
        base_sha: Option<String>,
        #[serde(default)]
        head_sha: Option<String>,
    },
    WatchingCompleted,
    RevertedObserved {
        revert_pr: u64,
    },
    PrClosedObserved,
    IssueClosedObserved,
    ItemBudgetExceeded {
        spent_usd: f64,
    },
    Retry {
        new_request_id: String,
        #[serde(default)]
        board_check: BoardRunCheck,
    },
    Rereview {
        #[serde(default)]
        board_check: BoardRunCheck,
    },
    ReviseRequested {
        new_request_id: String,
        max_fix_attempts: u32,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        feedback: Option<ReviseFeedback>,
    },
    ReviewEscalated {
        reason: HeldReason,
    },
    Dismiss,
    KillSwitchAborted {
        next_request_id: String,
    },
    Resume,
    SpecRequested {
        requested_at: String,
    },
    SpecDecided {
        decision: SpecDecision,
        by: String,
        #[serde(default)]
        feedback: Option<String>,
        decided_at: String,
    },
}

impl ItemEvent {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::IssueSeen { .. } => "issue_seen",
            Self::Admitted { .. } => "admitted",
            Self::ProviderSelected { .. } => "provider_selected",
            Self::StartInitiated => "start_initiated",
            Self::StartAccepted { .. } => "start_accepted",
            Self::StartDeferred { .. } => "start_deferred",
            Self::StartRefused { .. } => "start_refused",
            Self::RunObserved { .. } => "run_observed",
            Self::RunDone { .. } => "run_done",
            Self::RunEnded { .. } => "run_ended",
            Self::Published { .. } => "published",
            Self::PublishFailed => "publish_failed",
            Self::GatesEvaluated { .. } => "gates_evaluated",
            Self::CiObserved { .. } => "ci_observed",
            Self::HeadMoved { .. } => "head_moved",
            Self::MergedObserved { .. } => "merged_observed",
            Self::WatchStarted { .. } => "watch_started",
            Self::HealthChecked { .. } => "health_checked",
            Self::WatchDecided { .. } => "watch_decided",
            Self::WatchNeedsHuman { .. } => "watch_needs_human",
            Self::RevertIntended => "revert_intended",
            Self::RevertCalled => "revert_called",
            Self::RevertNotCreated { .. } => "revert_not_created",
            Self::RevertLookupMissed => "revert_lookup_missed",
            Self::RevertLinked { .. } => "revert_linked",
            Self::RevertCompared { .. } => "revert_compared",
            Self::WatchingCompleted => "watching_completed",
            Self::RevertedObserved { .. } => "reverted_observed",
            Self::PrClosedObserved => "pr_closed_observed",
            Self::IssueClosedObserved => "issue_closed_observed",
            Self::ItemBudgetExceeded { .. } => "item_budget_exceeded",
            Self::Retry { .. } => "retry",
            Self::Rereview { .. } => "rereview",
            Self::ReviseRequested { .. } => "revise_requested",
            Self::ReviewEscalated { .. } => "review_escalated",
            Self::Dismiss => "dismiss",
            Self::KillSwitchAborted { .. } => "kill_switch_aborted",
            Self::Resume => "resume",
            Self::SpecRequested { .. } => "spec_requested",
            Self::SpecDecided { .. } => "spec_decided",
        }
    }
}

pub const WORKER_REFUSED_CODE: &str = "worker_refused";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    TerminalState {
        stage: ItemStage,
        event: &'static str,
    },
    InvalidTransition {
        stage: ItemStage,
        event: &'static str,
    },
    TransientStartCode {
        code: String,
    },
    NonTransientStartCode {
        code: String,
    },
    EmptyField {
        field: &'static str,
    },
    DuplicateRequestId,
    ProviderAlreadySelected {
        provider: String,
    },
    HeadMismatch {
        gate_head: String,
        pr_head: String,
    },
    NoRunAttached,
    NoPrAttached,
    ResumeRequired,
    ResumeNotRequired,
    UnchangedHead {
        sha: String,
    },
    LiveRunActive {
        run: String,
    },
    UnconfirmedBuildRun,
    SpecNotPending,
    SpecApprovalRequired,
    FixAttemptsExhausted {
        fix_attempts: u32,
        max_fix_attempts: u32,
    },
}

impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TerminalState { stage, event } => {
                write!(f, "terminal stage '{}' rejects '{}'", stage.as_str(), event)
            }
            Self::InvalidTransition { stage, event } => {
                write!(
                    f,
                    "invalid event '{}' for stage '{}'",
                    event,
                    stage.as_str()
                )
            }
            Self::TransientStartCode { code } => {
                write!(f, "transient start refusal '{}' is not an event", code)
            }
            Self::NonTransientStartCode { code } => {
                write!(f, "non-transient start code '{}' cannot defer start", code)
            }
            Self::EmptyField { field } => write!(f, "required field '{}' must not be empty", field),
            Self::DuplicateRequestId => {
                write!(f, "new request_id must differ from previous request_id")
            }
            Self::ProviderAlreadySelected { provider } => {
                write!(f, "item already runs on provider '{}'", provider)
            }
            Self::HeadMismatch { gate_head, pr_head } => {
                write!(
                    f,
                    "gate head '{}' does not match PR head '{}'",
                    gate_head, pr_head
                )
            }
            Self::NoRunAttached => write!(f, "event requires an attached run"),
            Self::NoPrAttached => write!(f, "event requires an attached PR"),
            Self::ResumeRequired => write!(f, "human resume is required before starting"),
            Self::ResumeNotRequired => write!(f, "item is not waiting for human resume"),
            Self::UnchangedHead { sha } => write!(f, "head sha '{}' is unchanged", sha),
            Self::LiveRunActive { run } => {
                write!(f, "cannot retry while run '{}' is still active", run)
            }
            Self::UnconfirmedBuildRun => {
                write!(
                    f,
                    "cannot retry unconfirmed build until board observation confirms no live run"
                )
            }
            Self::SpecNotPending => write!(f, "item has no spec waiting for approval"),
            Self::SpecApprovalRequired => {
                write!(f, "spec approval is required before starting a build")
            }
            Self::FixAttemptsExhausted {
                fix_attempts,
                max_fix_attempts,
            } => {
                write!(
                    f,
                    "auto-revise cap reached ({fix_attempts}/{max_fix_attempts})"
                )
            }
        }
    }
}

impl std::error::Error for Rejected {}

fn require_non_empty(value: &str, field: &'static str) -> Result<String, Rejected> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Rejected::EmptyField { field });
    }
    Ok(trimmed.to_string())
}

pub fn admit_issue(
    id: impl Into<String>,
    issue: IssueRef,
    trusted: bool,
    work_type: WorkType,
    request_id: Option<String>,
) -> Result<ItemState, Rejected> {
    let candidate = ItemState::candidate(id, issue);
    next(
        &candidate,
        ItemEvent::IssueSeen {
            trusted,
            work_type,
            request_id,
        },
    )
}

pub fn next(state: &ItemState, event: ItemEvent) -> Result<ItemState, Rejected> {
    let stage = state.stage();
    let event_name = event.kind_name();

    if stage.is_terminal() {
        return Err(Rejected::TerminalState {
            stage,
            event: event_name,
        });
    }

    match event {
        ItemEvent::IssueSeen {
            trusted,
            work_type,
            request_id,
        } => handle_issue_seen(state, trusted, work_type, request_id),
        ItemEvent::Admitted {
            by,
            work_type,
            request_id,
        } => handle_admitted(state, &by, work_type, &request_id),
        ItemEvent::ProviderSelected { provider } => handle_provider_selected(state, &provider),
        ItemEvent::StartInitiated => handle_start_initiated(state),
        ItemEvent::StartAccepted { run } => handle_start_accepted(state, &run),
        ItemEvent::StartDeferred { code } => handle_start_deferred(state, &code),
        ItemEvent::StartRefused { code } => handle_start_refused(state, &code),
        ItemEvent::RunObserved { desired, waiting } => handle_run_observed(state, desired, waiting),
        ItemEvent::RunDone { sha } => handle_run_done(state, &sha),
        ItemEvent::RunEnded { outcome, code } => handle_run_ended(state, outcome, code),
        ItemEvent::Published { pr } => handle_published(state, pr),
        ItemEvent::PublishFailed => handle_publish_failed(state),
        ItemEvent::GatesEvaluated { report, at } => handle_gates_evaluated(state, report, at),
        ItemEvent::CiObserved { status } => handle_ci_observed(state, status),
        ItemEvent::HeadMoved { sha } => handle_head_moved(state, &sha),
        ItemEvent::MergedObserved {
            sha,
            watch_main_ci,
            at,
        } => handle_merged_observed(state, &sha, watch_main_ci, at),
        ItemEvent::WatchStarted { until, pr } => handle_watch_started(state, until, pr),
        ItemEvent::HealthChecked { url, status, at } => {
            handle_health_checked(state, &url, status, at)
        }
        ItemEvent::WatchDecided {
            outcome,
            resume_seq,
        } => handle_watch_decided(state, outcome, resume_seq),
        ItemEvent::WatchNeedsHuman { reason } => {
            change_failed_watch(state, "watch_needs_human", |record| {
                record.ask_human(reason)
            })
        }
        ItemEvent::RevertIntended => {
            change_failed_watch(state, "revert_intended", PostMergeRecord::intend_revert)
        }
        ItemEvent::RevertCalled => {
            change_failed_watch(state, "revert_called", PostMergeRecord::call_revert)
        }
        ItemEvent::RevertNotCreated { reason } => {
            change_failed_watch(state, "revert_not_created", |record| {
                record.refuse_revert(reason)
            })
        }
        ItemEvent::RevertLookupMissed => {
            change_failed_watch(state, "revert_lookup_missed", PostMergeRecord::miss_revert)
        }
        ItemEvent::RevertLinked { number, url } => {
            change_failed_watch(state, "revert_linked", |record| {
                record.link_revert(number, url)
            })
        }
        ItemEvent::RevertCompared {
            check,
            base_sha,
            head_sha,
        } => change_failed_watch(state, "revert_compared", |record| {
            record.compare_linked_revert(check, base_sha, head_sha)
        }),
        ItemEvent::WatchingCompleted => handle_watching_completed(state),
        ItemEvent::RevertedObserved { revert_pr } => handle_reverted_observed(state, revert_pr),
        ItemEvent::PrClosedObserved => handle_pr_closed(state),
        ItemEvent::IssueClosedObserved => handle_issue_closed(state),
        ItemEvent::ItemBudgetExceeded { spent_usd } => {
            handle_item_budget_exceeded(state, spent_usd)
        }
        ItemEvent::Retry {
            new_request_id,
            board_check,
        } => handle_retry(state, &new_request_id, &board_check),
        ItemEvent::Rereview { board_check } => handle_rereview(state, &board_check),
        ItemEvent::ReviseRequested {
            new_request_id,
            max_fix_attempts,
            reason: _,
            feedback,
        } => handle_revise_requested(state, &new_request_id, max_fix_attempts, feedback),
        ItemEvent::ReviewEscalated { reason } => handle_review_escalated(state, reason),
        ItemEvent::Dismiss => {
            let mut next_state = state.clone();
            next_state.data = StageData::Rejected {
                reason: RejectedReason::Dismissed,
            };
            Ok(next_state)
        }
        ItemEvent::KillSwitchAborted { next_request_id } => {
            handle_kill_switch_aborted(state, &next_request_id)
        }
        ItemEvent::Resume => handle_resume(state),
        ItemEvent::SpecRequested { requested_at } => handle_spec_requested(state, &requested_at),
        ItemEvent::SpecDecided {
            decision,
            by,
            feedback,
            decided_at,
        } => handle_spec_decided(state, decision, &by, feedback, &decided_at),
    }
}

fn handle_issue_seen(
    state: &ItemState,
    trusted: bool,
    work_type: WorkType,
    request_id: Option<String>,
) -> Result<ItemState, Rejected> {
    if !matches!(state.data, StageData::Candidate) {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "issue_seen",
        });
    }
    let mut next_state = state.clone();
    next_state.work_type = Some(work_type);
    if trusted {
        let req = require_non_empty(request_id.as_deref().unwrap_or(""), "request_id")?;
        next_state.trust = Some(TrustKind::Trusted);
        next_state.last_request_id = Some(req.clone());
        next_state.data = StageData::Queued {
            request_id: req,
            resume_required: false,
        };
    } else {
        next_state.trust = None;
        next_state.data = StageData::Ignored;
    }
    Ok(next_state)
}

fn handle_admitted(
    state: &ItemState,
    by: &str,
    work_type: WorkType,
    request_id: &str,
) -> Result<ItemState, Rejected> {
    if !matches!(state.data, StageData::Ignored) {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "admitted",
        });
    }
    let _ = require_non_empty(by, "by")?;
    let req = require_non_empty(request_id, "request_id")?;
    let mut next_state = state.clone();
    next_state.work_type = Some(work_type);
    next_state.trust = Some(TrustKind::Admitted);
    next_state.last_request_id = Some(req.clone());
    next_state.data = StageData::Queued {
        request_id: req,
        resume_required: false,
    };
    Ok(next_state)
}

fn handle_provider_selected(state: &ItemState, provider: &str) -> Result<ItemState, Rejected> {
    let selected = require_non_empty(provider, "provider")?;
    if let Some(existing) = &state.provider {
        return Err(Rejected::ProviderAlreadySelected {
            provider: existing.clone(),
        });
    }
    let mut next_state = state.clone();
    next_state.provider = Some(selected);
    Ok(next_state)
}

fn handle_start_initiated(state: &ItemState) -> Result<ItemState, Rejected> {
    let StageData::Queued {
        request_id,
        resume_required,
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "start_initiated",
        });
    };
    if *resume_required {
        return Err(Rejected::ResumeRequired);
    }
    if state.is_spec_blocking_build() || state.has_spec_changes_requested() {
        return Err(Rejected::SpecApprovalRequired);
    }
    let mut next_state = state.clone();
    next_state.data = StageData::Building {
        request_id: request_id.clone(),
        run: None,
    };
    Ok(next_state)
}

fn handle_start_accepted(state: &ItemState, run: &str) -> Result<ItemState, Rejected> {
    let run_id = require_non_empty(run, "run")?;
    match &state.data {
        StageData::Queued {
            request_id,
            resume_required,
        } => {
            if *resume_required {
                return Err(Rejected::ResumeRequired);
            }
            if state.is_spec_blocking_build() || state.has_spec_changes_requested() {
                return Err(Rejected::SpecApprovalRequired);
            }
            let mut next_state = state.clone();
            next_state.data = StageData::Building {
                request_id: request_id.clone(),
                run: Some(run_id),
            };
            Ok(next_state)
        }
        StageData::Building {
            request_id,
            run: None,
        } => {
            if state.is_spec_blocking_build() {
                return Err(Rejected::SpecApprovalRequired);
            }
            let mut next_state = state.clone();
            next_state.data = StageData::Building {
                request_id: request_id.clone(),
                run: Some(run_id),
            };
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "start_accepted",
        }),
    }
}

fn handle_start_deferred(state: &ItemState, code: &str) -> Result<ItemState, Rejected> {
    let trimmed = require_non_empty(code, "code")?;
    if !is_transient_start_code(&trimmed) && trimmed != WORKER_REFUSED_CODE {
        return Err(Rejected::NonTransientStartCode { code: trimmed });
    }
    let StageData::Building {
        request_id,
        run: None,
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "start_deferred",
        });
    };
    let mut next_state = state.clone();
    next_state.data = StageData::Queued {
        request_id: request_id.clone(),
        resume_required: false,
    };
    Ok(next_state)
}

fn handle_start_refused(state: &ItemState, code: &str) -> Result<ItemState, Rejected> {
    let trimmed = require_non_empty(code, "code")?;
    if is_transient_start_code(&trimmed) {
        return Err(Rejected::TransientStartCode { code: trimmed });
    }
    if !matches!(
        state.data,
        StageData::Queued { .. } | StageData::Building { run: None, .. }
    ) {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "start_refused",
        });
    }
    let mut next_state = state.clone();
    next_state.data = StageData::Failed {
        code: trimmed,
        aborted_by_human: false,
    };
    Ok(next_state)
}

fn handle_run_observed(
    state: &ItemState,
    desired: RunDesired,
    waiting: WaitingKind,
) -> Result<ItemState, Rejected> {
    match &state.data {
        StageData::Building { request_id, run } => {
            if run.is_none() {
                return Err(Rejected::NoRunAttached);
            }
            if waiting == WaitingKind::Human {
                let mut next_state = state.clone();
                next_state.data = StageData::Held {
                    reason: HeldReason::NeedsHuman,
                    previous: Box::new(HeldPreviousStage::Building {
                        request_id: request_id.clone(),
                        run: run.clone(),
                        run_confirmed_absent: false,
                    }),
                };
                Ok(next_state)
            } else {
                Ok(state.clone())
            }
        }
        StageData::Held {
            reason: HeldReason::NeedsHuman,
            previous,
        } => {
            if waiting == WaitingKind::Human {
                return Ok(state.clone());
            }
            if !matches!(
                desired,
                RunDesired::Live | RunDesired::Paused | RunDesired::Held
            ) {
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "run_observed",
                });
            }
            let HeldPreviousStage::Building {
                request_id, run, ..
            } = previous.as_ref()
            else {
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "run_observed",
                });
            };
            let mut next_state = state.clone();
            next_state.data = StageData::Building {
                request_id: request_id.clone(),
                run: run.clone(),
            };
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "run_observed",
        }),
    }
}

fn handle_run_done(state: &ItemState, sha: &str) -> Result<ItemState, Rejected> {
    let done_sha = require_non_empty(sha, "sha")?;
    let run = match &state.data {
        StageData::Building { run: Some(run), .. } => run.clone(),
        StageData::Building { run: None, .. } => return Err(Rejected::NoRunAttached),
        StageData::Held {
            reason: HeldReason::NeedsHuman,
            previous,
        } => match previous.as_ref() {
            HeldPreviousStage::Building { run: Some(run), .. } => run.clone(),
            _ => return Err(Rejected::NoRunAttached),
        },
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "run_done",
            });
        }
    };
    let mut next_state = state.clone();
    next_state.data = StageData::Verifying {
        substage: VerifySubstage::Publish,
        run,
        done_sha,
        pr: None,
        gates: None,
        ci_wait_since: None,
    };
    Ok(next_state)
}

fn push_previous_run(state: &mut ItemState, run_id: Option<&str>) {
    if let Some(prev_run) = run_id
        && !prev_run.is_empty()
        && !state
            .previous_runs
            .iter()
            .any(|existing| existing == prev_run)
    {
        state.previous_runs.push(prev_run.to_string());
    }
}

fn handle_run_ended(
    state: &ItemState,
    outcome: RunEndOutcome,
    code: Option<String>,
) -> Result<ItemState, Rejected> {
    if !matches!(
        state.data,
        StageData::Building { .. } | StageData::Held { .. }
    ) {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "run_ended",
        });
    }
    let resolved_code = code
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| match outcome {
            RunEndOutcome::Aborted => "run_aborted".to_string(),
            RunEndOutcome::Failed => "run_failed".to_string(),
        });
    let mut next_state = state.clone();
    push_previous_run(&mut next_state, state.active_run());
    next_state.data = StageData::Failed {
        code: resolved_code,
        aborted_by_human: outcome == RunEndOutcome::Aborted,
    };
    Ok(next_state)
}

fn handle_published(state: &ItemState, pr: PrRef) -> Result<ItemState, Rejected> {
    let StageData::Verifying {
        substage: VerifySubstage::Publish,
        run,
        done_sha,
        ..
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "published",
        });
    };
    let _ = require_non_empty(&pr.url, "pr.url")?;
    let head_sha = require_non_empty(&pr.head_sha, "pr.head_sha")?;
    let mut normalized_pr = pr;
    normalized_pr.head_sha = head_sha;
    let mut next_state = state.clone();
    next_state.data = StageData::Verifying {
        substage: VerifySubstage::Gates,
        run: run.clone(),
        done_sha: done_sha.clone(),
        pr: Some(normalized_pr),
        gates: None,
        ci_wait_since: None,
    };
    Ok(next_state)
}

fn handle_publish_failed(state: &ItemState) -> Result<ItemState, Rejected> {
    let StageData::Verifying {
        substage: VerifySubstage::Publish,
        run,
        done_sha,
        pr,
        gates,
        ci_wait_since,
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "publish_failed",
        });
    };
    let mut next_state = state.clone();
    next_state.data = StageData::Held {
        reason: HeldReason::PublishFailed,
        previous: Box::new(HeldPreviousStage::Verifying {
            substage: VerifySubstage::Publish,
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: pr.clone(),
            gates: gates.clone(),
            ci_wait_since: *ci_wait_since,
        }),
    };
    Ok(next_state)
}

fn handle_gates_evaluated(
    state: &ItemState,
    report: GateReport,
    at: Timestamp,
) -> Result<ItemState, Rejected> {
    let StageData::Verifying {
        substage: VerifySubstage::Gates,
        run,
        done_sha,
        pr: Some(pr),
        ..
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "gates_evaluated",
        });
    };
    if report.head_sha != pr.head_sha {
        return Err(Rejected::HeadMismatch {
            gate_head: report.head_sha,
            pr_head: pr.head_sha.clone(),
        });
    }
    let mut next_state = state.clone();
    let touched_protected = !report.protected_paths.is_empty()
        || report.failure_reason == Some(HeldReason::ProtectedPath);
    if touched_protected {
        next_state.protected_touched = true;
    }

    let failure = if touched_protected {
        Some(HeldReason::ProtectedPath)
    } else if report.diff_integrity != DiffIntegrity::Complete {
        Some(HeldReason::DiffIncomplete)
    } else if report.failure_reason == Some(HeldReason::TooLarge) {
        Some(HeldReason::TooLarge)
    } else if report.comment_policy_violations > 0
        || report.failure_reason == Some(HeldReason::CommentPolicy)
    {
        Some(HeldReason::CommentPolicy)
    } else if !report.passed {
        Some(report.failure_reason.unwrap_or(HeldReason::TooLarge))
    } else {
        None
    };

    if let Some(reason) = failure {
        next_state.data = StageData::Held {
            reason,
            previous: Box::new(HeldPreviousStage::Verifying {
                substage: VerifySubstage::Gates,
                run: run.clone(),
                done_sha: done_sha.clone(),
                pr: Some(pr.clone()),
                gates: Some(report),
                ci_wait_since: None,
            }),
        };
    } else {
        next_state.data = StageData::Verifying {
            substage: VerifySubstage::Ci,
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: Some(pr.clone()),
            gates: Some(report),
            ci_wait_since: Some(at),
        };
    }
    Ok(next_state)
}

fn handle_ci_observed(state: &ItemState, status: CiStatus) -> Result<ItemState, Rejected> {
    let StageData::Verifying {
        substage: VerifySubstage::Ci,
        run,
        done_sha,
        pr: Some(pr),
        gates: Some(gates),
        ci_wait_since,
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "ci_observed",
        });
    };
    if gates.head_sha != pr.head_sha {
        return Err(Rejected::HeadMismatch {
            gate_head: gates.head_sha.clone(),
            pr_head: pr.head_sha.clone(),
        });
    }
    let mut next_state = state.clone();
    match status {
        CiStatus::Pending => Ok(next_state),
        CiStatus::Green | CiStatus::NoneAfterGrace => {
            next_state.data = StageData::Ready {
                run: run.clone(),
                done_sha: done_sha.clone(),
                pr: pr.clone(),
                head_sha: pr.head_sha.clone(),
            };
            Ok(next_state)
        }
        CiStatus::Red => {
            next_state.data = StageData::Held {
                reason: HeldReason::CiRed,
                previous: Box::new(HeldPreviousStage::Verifying {
                    substage: VerifySubstage::Ci,
                    run: run.clone(),
                    done_sha: done_sha.clone(),
                    pr: Some(pr.clone()),
                    gates: Some(gates.clone()),
                    ci_wait_since: *ci_wait_since,
                }),
            };
            Ok(next_state)
        }
    }
}

fn handle_head_moved(state: &ItemState, sha: &str) -> Result<ItemState, Rejected> {
    let new_sha = require_non_empty(sha, "sha")?;
    let (run, done_sha, mut pr) = match &state.data {
        StageData::Ready {
            run,
            done_sha,
            pr,
            head_sha,
        } => {
            if *head_sha == new_sha {
                return Err(Rejected::UnchangedHead { sha: new_sha });
            }
            (run.clone(), done_sha.clone(), pr.clone())
        }
        StageData::Verifying {
            substage: VerifySubstage::Gates | VerifySubstage::Ci,
            run,
            done_sha,
            pr: Some(pr),
            ..
        } => {
            if pr.head_sha == new_sha {
                return Err(Rejected::UnchangedHead { sha: new_sha });
            }
            (run.clone(), done_sha.clone(), pr.clone())
        }
        StageData::Held {
            reason: HeldReason::TooLarge | HeldReason::DiffIncomplete | HeldReason::CommentPolicy,
            previous,
        } => match previous.as_ref() {
            HeldPreviousStage::Verifying {
                run,
                done_sha,
                pr: Some(pr),
                ..
            } => {
                if pr.head_sha == new_sha {
                    return Err(Rejected::UnchangedHead { sha: new_sha });
                }
                (run.clone(), done_sha.clone(), pr.clone())
            }
            _ => {
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "head_moved",
                });
            }
        },
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "head_moved",
            });
        }
    };
    pr.head_sha = new_sha;
    let mut next_state = state.clone();
    next_state.data = StageData::Verifying {
        substage: VerifySubstage::Gates,
        run,
        done_sha,
        pr: Some(pr),
        gates: None,
        ci_wait_since: None,
    };
    Ok(next_state)
}

fn handle_merged_observed(
    state: &ItemState,
    sha: &str,
    watch_main_ci: bool,
    at: Timestamp,
) -> Result<ItemState, Rejected> {
    let merge_sha = require_non_empty(sha, "sha")?;
    match &state.data {
        StageData::Ready { .. } => {}
        StageData::Verifying { .. } | StageData::Held { .. } => {
            if state.attached_pr().is_none() {
                return Err(Rejected::NoPrAttached);
            }
        }
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "merged_observed",
            });
        }
    }
    let mut next_state = state.clone();
    next_state.data = if watch_main_ci {
        StageData::Watching {
            merge_sha,
            since: at,
        }
    } else {
        StageData::Merged { merge_sha }
    };
    Ok(next_state)
}

fn watch_result(state: &ItemState) -> Option<WatchResult> {
    state
        .post_merge
        .as_ref()
        .map(|record| record.outcome.result)
}

fn handle_watch_started(
    state: &ItemState,
    until: Timestamp,
    pr: Option<PrRef>,
) -> Result<ItemState, Rejected> {
    match &state.data {
        StageData::Watching { since, .. } if state.post_merge.is_none() => {
            let mut next_state = state.clone();
            next_state.post_merge = Some(PostMergeRecord::watching(*since, until, pr));
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "watch_started",
        }),
    }
}

fn handle_health_checked(
    state: &ItemState,
    url: &str,
    status: Option<u16>,
    at: Timestamp,
) -> Result<ItemState, Rejected> {
    let mut next_state = state.clone();
    match (&state.data, next_state.post_merge.as_mut()) {
        (StageData::Watching { since, .. }, Some(record))
            if record.outcome.result == WatchResult::Watching =>
        {
            let progress = record
                .health
                .take()
                .unwrap_or_else(|| HealthProgress::start(url));
            record.health = Some(progress.record(*since, url, status, at));
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "health_checked",
        }),
    }
}

fn handle_watch_decided(
    state: &ItemState,
    outcome: WatchOutcome,
    resume_seq: u64,
) -> Result<ItemState, Rejected> {
    let mut next_state = state.clone();
    match (&state.data, next_state.post_merge.as_mut()) {
        (StageData::Watching { merge_sha, .. }, Some(record))
            if record.outcome.result == WatchResult::Watching
                && outcome.result != WatchResult::Watching =>
        {
            if outcome.result == WatchResult::Failed {
                record.resume_seq = Some(resume_seq);
            } else {
                next_state.data = StageData::Merged {
                    merge_sha: merge_sha.clone(),
                };
            }
            record.outcome = outcome;
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "watch_decided",
        }),
    }
}

fn change_failed_watch(
    state: &ItemState,
    event: &'static str,
    change: impl FnOnce(&mut PostMergeRecord) -> bool,
) -> Result<ItemState, Rejected> {
    let mut next_state = state.clone();
    let changed = matches!(state.data, StageData::Watching { .. })
        && next_state
            .post_merge
            .as_mut()
            .filter(|record| record.outcome.result == WatchResult::Failed)
            .is_some_and(change);
    if changed {
        Ok(next_state)
    } else {
        Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event,
        })
    }
}

fn handle_watching_completed(state: &ItemState) -> Result<ItemState, Rejected> {
    match &state.data {
        StageData::Watching { merge_sha, .. }
            if watch_result(state) != Some(WatchResult::Watching) =>
        {
            let mut next_state = state.clone();
            next_state.data = StageData::Merged {
                merge_sha: merge_sha.clone(),
            };
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "watching_completed",
        }),
    }
}

fn handle_reverted_observed(state: &ItemState, revert_pr: u64) -> Result<ItemState, Rejected> {
    if !matches!(state.data, StageData::Watching { .. }) {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "reverted_observed",
        });
    }
    let mut next_state = state.clone();
    next_state.data = StageData::Reverted { revert_pr };
    Ok(next_state)
}

fn handle_pr_closed(state: &ItemState) -> Result<ItemState, Rejected> {
    if state.attached_pr().is_none() {
        return Err(Rejected::NoPrAttached);
    }
    let mut next_state = state.clone();
    next_state.data = StageData::Rejected {
        reason: RejectedReason::PrClosed,
    };
    Ok(next_state)
}

fn handle_issue_closed(state: &ItemState) -> Result<ItemState, Rejected> {
    let mut next_state = state.clone();
    match &state.data {
        StageData::Candidate | StageData::Ignored | StageData::Queued { .. } => {
            next_state.data = StageData::Rejected {
                reason: RejectedReason::IssueClosed,
            };
            Ok(next_state)
        }
        StageData::Building { request_id, run } => {
            next_state.data = StageData::Held {
                reason: HeldReason::IssueClosed,
                previous: Box::new(HeldPreviousStage::Building {
                    request_id: request_id.clone(),
                    run: run.clone(),
                    run_confirmed_absent: false,
                }),
            };
            Ok(next_state)
        }
        StageData::Verifying {
            substage,
            run,
            done_sha,
            pr,
            gates,
            ci_wait_since,
        } => {
            next_state.data = StageData::Held {
                reason: HeldReason::IssueClosed,
                previous: Box::new(HeldPreviousStage::Verifying {
                    substage: *substage,
                    run: run.clone(),
                    done_sha: done_sha.clone(),
                    pr: pr.clone(),
                    gates: gates.clone(),
                    ci_wait_since: *ci_wait_since,
                }),
            };
            Ok(next_state)
        }
        StageData::Ready {
            run,
            done_sha,
            pr,
            head_sha,
        } => {
            next_state.data = StageData::Held {
                reason: HeldReason::IssueClosed,
                previous: Box::new(HeldPreviousStage::Ready {
                    run: run.clone(),
                    done_sha: done_sha.clone(),
                    pr: pr.clone(),
                    head_sha: head_sha.clone(),
                }),
            };
            Ok(next_state)
        }
        StageData::Held { previous, .. } => {
            next_state.data = StageData::Held {
                reason: HeldReason::IssueClosed,
                previous: previous.clone(),
            };
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "issue_closed_observed",
        }),
    }
}

fn handle_item_budget_exceeded(state: &ItemState, spent_usd: f64) -> Result<ItemState, Rejected> {
    if !spent_usd.is_finite() || spent_usd < 0.0 {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "item_budget_exceeded",
        });
    }
    let previous = match &state.data {
        StageData::Building { request_id, run } => HeldPreviousStage::Building {
            request_id: request_id.clone(),
            run: run.clone(),
            run_confirmed_absent: false,
        },
        StageData::Verifying {
            substage,
            run,
            done_sha,
            pr,
            gates,
            ci_wait_since,
        } => HeldPreviousStage::Verifying {
            substage: *substage,
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: pr.clone(),
            gates: gates.clone(),
            ci_wait_since: *ci_wait_since,
        },
        StageData::Ready {
            run,
            done_sha,
            pr,
            head_sha,
        } => HeldPreviousStage::Ready {
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: pr.clone(),
            head_sha: head_sha.clone(),
        },
        StageData::Queued { request_id, .. } if !state.previous_runs.is_empty() => {
            HeldPreviousStage::Building {
                request_id: request_id.clone(),
                run: None,
                run_confirmed_absent: true,
            }
        }
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "item_budget_exceeded",
            });
        }
    };
    let mut next_state = state.clone();
    next_state.data = StageData::Held {
        reason: HeldReason::ItemBudget,
        previous: Box::new(previous),
    };
    Ok(next_state)
}

fn handle_retry(
    state: &ItemState,
    new_request_id: &str,
    board_check: &BoardRunCheck,
) -> Result<ItemState, Rejected> {
    match &state.data {
        StageData::Failed { .. } | StageData::Verifying { .. } | StageData::Ready { .. } => {
            if let Some(run) = board_check.live_run_id() {
                return Err(Rejected::LiveRunActive {
                    run: run.to_string(),
                });
            }
        }
        StageData::Held { .. } => {
            if let Some(run) = state.live_build_run() {
                return Err(Rejected::LiveRunActive {
                    run: run.to_string(),
                });
            }
            if let Some(run) = board_check.live_run_id() {
                return Err(Rejected::LiveRunActive {
                    run: run.to_string(),
                });
            }
            if state.has_unconfirmed_build_run() && !board_check.confirmed_no_live_run() {
                return Err(Rejected::UnconfirmedBuildRun);
            }
        }
        StageData::Building { run: Some(run), .. } => {
            return Err(Rejected::LiveRunActive { run: run.clone() });
        }
        StageData::Building { run: None, .. } => {
            if let Some(run) = board_check.live_run_id() {
                return Err(Rejected::LiveRunActive {
                    run: run.to_string(),
                });
            }
            if !state.is_spec_changes_requested() {
                if !board_check.confirmed_no_live_run() {
                    return Err(Rejected::UnconfirmedBuildRun);
                }
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "retry",
                });
            }
        }
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "retry",
            });
        }
    }
    let req = require_non_empty(new_request_id, "new_request_id")?;
    if state.last_request_id.as_deref() == Some(req.as_str()) {
        return Err(Rejected::DuplicateRequestId);
    }
    let mut next_state = state.clone();
    push_previous_run(&mut next_state, state.active_run());
    if let Some(prev_pr) = state.attached_pr() {
        if let Some(existing) = next_state
            .previous_prs
            .iter_mut()
            .find(|p| p.number == prev_pr.number)
        {
            *existing = prev_pr.clone();
        } else {
            next_state.previous_prs.push(prev_pr.clone());
        }
    }
    next_state.revise_feedback = None;
    next_state.last_request_id = Some(req.clone());
    next_state.retry_count = next_state.retry_count.saturating_add(1);
    next_state.data = StageData::Queued {
        request_id: req,
        resume_required: false,
    };
    Ok(next_state)
}

fn handle_rereview(state: &ItemState, board_check: &BoardRunCheck) -> Result<ItemState, Rejected> {
    if let Some(run) = state.live_build_run() {
        return Err(Rejected::LiveRunActive {
            run: run.to_string(),
        });
    }
    if let Some(run) = board_check.live_run_id() {
        return Err(Rejected::LiveRunActive {
            run: run.to_string(),
        });
    }
    let (run, done_sha, pr) = match &state.data {
        StageData::Verifying {
            run,
            done_sha,
            pr: Some(pr),
            ..
        } => (run.clone(), done_sha.clone(), pr.clone()),
        StageData::Ready {
            run, done_sha, pr, ..
        } => (run.clone(), done_sha.clone(), pr.clone()),
        StageData::Held { previous, .. } => match previous.as_ref() {
            HeldPreviousStage::Verifying {
                run,
                done_sha,
                pr: Some(pr),
                ..
            }
            | HeldPreviousStage::Ready {
                run, done_sha, pr, ..
            } => (run.clone(), done_sha.clone(), pr.clone()),
            HeldPreviousStage::Building { .. } | HeldPreviousStage::Verifying { pr: None, .. } => {
                return Err(Rejected::NoPrAttached);
            }
        },
        StageData::Verifying { pr: None, .. }
        | StageData::Building { .. }
        | StageData::Failed { .. }
        | StageData::Queued { .. }
        | StageData::Candidate
        | StageData::Ignored => return Err(Rejected::NoPrAttached),
        StageData::Watching { .. }
        | StageData::Merged { .. }
        | StageData::Reverted { .. }
        | StageData::Rejected { .. } => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "rereview",
            });
        }
    };
    let mut next_state = state.clone();
    next_state.retry_count = next_state.retry_count.saturating_add(1);
    next_state.data = StageData::Verifying {
        substage: VerifySubstage::Gates,
        run,
        done_sha,
        pr: Some(pr),
        gates: None,
        ci_wait_since: None,
    };
    Ok(next_state)
}

fn handle_kill_switch_aborted(
    state: &ItemState,
    next_request_id: &str,
) -> Result<ItemState, Rejected> {
    if !state.is_unpublished_build() {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "kill_switch_aborted",
        });
    }
    match &state.data {
        StageData::Building { .. }
        | StageData::Held {
            reason: HeldReason::NeedsHuman,
            ..
        } => {
            let req = require_non_empty(next_request_id, "next_request_id")?;
            if state.last_request_id.as_deref() == Some(req.as_str()) {
                return Err(Rejected::DuplicateRequestId);
            }
            let mut next_state = state.clone();
            push_previous_run(&mut next_state, state.active_run());
            next_state.last_request_id = Some(req.clone());
            next_state.data = StageData::Queued {
                request_id: req,
                resume_required: true,
            };
            Ok(next_state)
        }
        StageData::Held { reason, previous } => {
            let HeldPreviousStage::Building { request_id, .. } = previous.as_ref() else {
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "kill_switch_aborted",
                });
            };
            let mut next_state = state.clone();
            push_previous_run(&mut next_state, state.active_run());
            next_state.data = StageData::Held {
                reason: *reason,
                previous: Box::new(HeldPreviousStage::Building {
                    request_id: request_id.clone(),
                    run: None,
                    run_confirmed_absent: true,
                }),
            };
            Ok(next_state)
        }
        _ => Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "kill_switch_aborted",
        }),
    }
}

fn handle_resume(state: &ItemState) -> Result<ItemState, Rejected> {
    let StageData::Queued {
        request_id,
        resume_required,
    } = &state.data
    else {
        return Err(Rejected::InvalidTransition {
            stage: state.stage(),
            event: "resume",
        });
    };
    if !*resume_required {
        return Err(Rejected::ResumeNotRequired);
    }
    let mut next_state = state.clone();
    next_state.data = StageData::Queued {
        request_id: request_id.clone(),
        resume_required: false,
    };
    Ok(next_state)
}

fn handle_spec_requested(state: &ItemState, requested_at: &str) -> Result<ItemState, Rejected> {
    let at = require_non_empty(requested_at, "requested_at")?;
    let request_id = match &state.data {
        StageData::Queued {
            request_id,
            resume_required,
        } => {
            if *resume_required {
                return Err(Rejected::ResumeRequired);
            }
            if state.is_spec_approved() {
                return Err(Rejected::InvalidTransition {
                    stage: state.stage(),
                    event: "spec_requested",
                });
            }
            request_id.clone()
        }
        StageData::Building {
            request_id,
            run: None,
        } if state.is_spec_changes_requested() => request_id.clone(),
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "spec_requested",
            });
        }
    };
    let prev_rounds = state.spec_approval.as_ref().map_or(0, |s| s.rounds);
    let prev_feedback = state
        .spec_approval
        .as_ref()
        .and_then(|s| s.feedback.clone());
    let sent_at = state.has_spec_changes_requested().then(|| at.clone());
    let mut next_state = state.clone();
    next_state.spec_approval = Some(SpecApprovalRecord {
        state: SpecApprovalState::Pending,
        requested_at: Some(at),
        decided_at: None,
        by: None,
        feedback: prev_feedback,
        rounds: prev_rounds,
        sent_at,
    });
    next_state.data = StageData::Building {
        request_id,
        run: None,
    };
    Ok(next_state)
}

fn handle_spec_decided(
    state: &ItemState,
    decision: SpecDecision,
    by: &str,
    feedback: Option<String>,
    decided_at: &str,
) -> Result<ItemState, Rejected> {
    let auto_approve = decision == SpecDecision::Approve && by.trim() == "auto";
    let auto_approvable_changes = matches!(
        state.data,
        StageData::Queued { .. } | StageData::Building { run: None, .. }
    ) && state.has_spec_changes_requested();
    if !state.is_spec_pending() && !(auto_approve && auto_approvable_changes) {
        return Err(Rejected::SpecNotPending);
    }
    let actor = require_non_empty(by, "by")?;
    let at = require_non_empty(decided_at, "decided_at")?;
    let prev = state
        .spec_approval
        .clone()
        .ok_or(Rejected::SpecNotPending)?;
    let clean_feedback = feedback
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let (next_spec_state, next_rounds) = match decision {
        SpecDecision::Approve => (SpecApprovalState::Approved, prev.rounds),
        SpecDecision::ChangesRequested => (
            SpecApprovalState::ChangesRequested,
            prev.rounds.saturating_add(1),
        ),
    };
    let mut next_state = state.clone();
    next_state.spec_approval = Some(SpecApprovalRecord {
        state: next_spec_state,
        requested_at: prev.requested_at,
        decided_at: Some(at),
        by: Some(actor),
        feedback: clean_feedback.or(prev.feedback),
        rounds: next_rounds,
        sent_at: None,
    });
    Ok(next_state)
}

fn handle_revise_requested(
    state: &ItemState,
    new_request_id: &str,
    max_fix_attempts: u32,
    feedback: Option<ReviseFeedback>,
) -> Result<ItemState, Rejected> {
    let (prev_run, prev_pr) = match &state.data {
        StageData::Verifying {
            substage: VerifySubstage::Gates | VerifySubstage::Ci,
            run,
            pr: Some(pr),
            ..
        }
        | StageData::Ready { run, pr, .. } => (run.clone(), pr.clone()),
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "revise_requested",
            });
        }
    };
    let effective_cap = max_fix_attempts.min(MAX_FACTORY_FIX_ATTEMPTS);
    if state.fix_attempts >= effective_cap {
        return Err(Rejected::FixAttemptsExhausted {
            fix_attempts: state.fix_attempts,
            max_fix_attempts: effective_cap,
        });
    }
    let req = require_non_empty(new_request_id, "new_request_id")?;
    if state.last_request_id.as_deref() == Some(req.as_str()) {
        return Err(Rejected::DuplicateRequestId);
    }
    let mut next_state = state.clone();
    if !next_state
        .previous_runs
        .iter()
        .any(|existing| existing == &prev_run)
    {
        next_state.previous_runs.push(prev_run);
    }
    if let Some(existing) = next_state
        .previous_prs
        .iter_mut()
        .find(|p| p.number == prev_pr.number)
    {
        *existing = prev_pr;
    } else {
        next_state.previous_prs.push(prev_pr);
    }
    next_state.revise_feedback = feedback;
    next_state.last_request_id = Some(req.clone());
    next_state.fix_attempts = next_state.fix_attempts.saturating_add(1);
    next_state.data = StageData::Queued {
        request_id: req,
        resume_required: false,
    };
    Ok(next_state)
}

fn handle_review_escalated(state: &ItemState, reason: HeldReason) -> Result<ItemState, Rejected> {
    let previous = match &state.data {
        StageData::Verifying {
            substage: substage @ (VerifySubstage::Gates | VerifySubstage::Ci),
            run,
            done_sha,
            pr: Some(pr),
            gates,
            ci_wait_since,
        } => HeldPreviousStage::Verifying {
            substage: *substage,
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: Some(pr.clone()),
            gates: gates.clone(),
            ci_wait_since: *ci_wait_since,
        },
        StageData::Ready {
            run,
            done_sha,
            pr,
            head_sha,
        } => HeldPreviousStage::Ready {
            run: run.clone(),
            done_sha: done_sha.clone(),
            pr: pr.clone(),
            head_sha: head_sha.clone(),
        },
        _ => {
            return Err(Rejected::InvalidTransition {
                stage: state.stage(),
                event: "review_escalated",
            });
        }
    };
    let mut next_state = state.clone();
    next_state.data = StageData::Held {
        reason,
        previous: Box::new(previous),
    };
    Ok(next_state)
}
