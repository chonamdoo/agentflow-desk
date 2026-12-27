use af_review_gate::manifest::DiffIntegrity;
use serde::{Deserialize, Serialize};

use crate::regression::{PostMergeRecord, WatchResult};

pub type Timestamp = i64;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LocalDay(pub String);

impl LocalDay {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRef {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    #[serde(default)]
    pub labels: Vec<String>,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkType {
    Bug,
    Feature,
    Chore,
    Docs,
    Refactor,
    Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustKind {
    Trusted,
    Admitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifySubstage {
    Publish,
    Gates,
    Ci,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldReason {
    ProtectedPath,
    TooLarge,
    DiffIncomplete,
    CommentPolicy,
    CiRed,
    ItemBudget,
    NeedsHuman,
    PublishFailed,
    IssueClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectedReason {
    PrClosed,
    IssueClosed,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrRef {
    pub number: u64,
    pub url: String,
    pub head_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReport {
    pub passed: bool,
    pub head_sha: String,
    pub reviewable_lines: u32,
    pub reviewable_files: u32,
    #[serde(default)]
    pub protected_paths: Vec<String>,
    pub diff_integrity: DiffIntegrity,
    pub failure_reason: Option<HeldReason>,
    #[serde(default)]
    pub comment_policy_violations: u32,
    #[serde(default)]
    pub comment_policy_summary: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStage {
    Candidate,
    Ignored,
    Queued,
    Building,
    Verifying,
    Ready,
    Held,
    Watching,
    Merged,
    Reverted,
    Rejected,
    Failed,
}

impl ItemStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Ignored => "ignored",
            Self::Queued => "queued",
            Self::Building => "building",
            Self::Verifying => "verifying",
            Self::Ready => "ready",
            Self::Held => "held",
            Self::Watching => "watching",
            Self::Merged => "merged",
            Self::Reverted => "reverted",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Merged | Self::Rejected | Self::Reverted)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum HeldPreviousStage {
    Building {
        request_id: String,
        run: Option<String>,
        #[serde(default)]
        run_confirmed_absent: bool,
    },
    Verifying {
        substage: VerifySubstage,
        run: String,
        done_sha: String,
        pr: Option<PrRef>,
        gates: Option<GateReport>,
        ci_wait_since: Option<Timestamp>,
    },
    Ready {
        run: String,
        done_sha: String,
        pr: PrRef,
        head_sha: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum StageData {
    Candidate,
    Ignored,
    Queued {
        request_id: String,
        #[serde(default)]
        resume_required: bool,
    },
    Building {
        request_id: String,
        run: Option<String>,
    },
    Verifying {
        substage: VerifySubstage,
        run: String,
        done_sha: String,
        pr: Option<PrRef>,
        gates: Option<GateReport>,
        ci_wait_since: Option<Timestamp>,
    },
    Ready {
        run: String,
        done_sha: String,
        pr: PrRef,
        head_sha: String,
    },
    Held {
        reason: HeldReason,
        previous: Box<HeldPreviousStage>,
    },
    Watching {
        merge_sha: String,
        since: Timestamp,
    },
    Merged {
        merge_sha: String,
    },
    Reverted {
        revert_pr: u64,
    },
    Rejected {
        reason: RejectedReason,
    },
    Failed {
        code: String,
        aborted_by_human: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecApprovalState {
    Pending,
    Approved,
    ChangesRequested,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecApprovalRecord {
    pub state: SpecApprovalState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default)]
    pub rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviseFeedback {
    pub round: u8,
    pub pr_number: u64,
    pub head_sha: String,
    #[serde(default)]
    pub findings: Vec<String>,
}

pub fn step_for_stage(stage: &str, substage: Option<&str>) -> &'static str {
    match stage.trim().to_ascii_lowercase().as_str() {
        "candidate" => "candidate",
        "ignored" => "ignored",
        "queued" => "queued",
        "building" => "building",
        "verifying" => match substage.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("publish" | "publishing") => "publishing",
            Some("gates") => "gates",
            Some("ci") => "ci",
            _ => "ci",
        },
        "reviewing" | "ci" => "ci",
        "publishing" | "publish" => "publishing",
        "gates" => "gates",
        "ready" => "ready",
        "held" => "held",
        "watching" => "watching",
        "merged" => "merged",
        "reverted" => "reverted",
        "rejected" => "rejected",
        _ => "failed",
    }
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemState {
    pub id: String,
    pub issue: IssueRef,
    pub work_type: Option<WorkType>,
    pub trust: Option<TrustKind>,
    pub last_request_id: Option<String>,
    #[serde(default)]
    pub protected_touched: bool,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(
        default,
        rename = "fixAttempts",
        alias = "fix_attempts",
        skip_serializing_if = "is_zero_u32"
    )]
    pub fix_attempts: u32,
    #[serde(
        default,
        rename = "reviseFeedback",
        skip_serializing_if = "Option::is_none"
    )]
    pub revise_feedback: Option<ReviseFeedback>,
    #[serde(default, rename = "previousPrs", skip_serializing_if = "Vec::is_empty")]
    pub previous_prs: Vec<PrRef>,
    #[serde(
        default,
        rename = "previousRuns",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub previous_runs: Vec<String>,
    #[serde(
        default,
        rename = "specApproval",
        skip_serializing_if = "Option::is_none"
    )]
    pub spec_approval: Option<SpecApprovalRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, rename = "postMerge", skip_serializing_if = "Option::is_none")]
    pub post_merge: Option<PostMergeRecord>,
    pub data: StageData,
}

impl ItemState {
    pub fn candidate(id: impl Into<String>, issue: IssueRef) -> Self {
        Self {
            id: id.into(),
            issue,
            work_type: None,
            trust: None,
            last_request_id: None,
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data: StageData::Candidate,
        }
    }

    pub fn stage(&self) -> ItemStage {
        match &self.data {
            StageData::Candidate => ItemStage::Candidate,
            StageData::Ignored => ItemStage::Ignored,
            StageData::Queued { .. } => ItemStage::Queued,
            StageData::Building { .. } => ItemStage::Building,
            StageData::Verifying { .. } => ItemStage::Verifying,
            StageData::Ready { .. } => ItemStage::Ready,
            StageData::Held { .. } => ItemStage::Held,
            StageData::Watching { .. } => ItemStage::Watching,
            StageData::Merged { .. } => ItemStage::Merged,
            StageData::Reverted { .. } => ItemStage::Reverted,
            StageData::Rejected { .. } => ItemStage::Rejected,
            StageData::Failed { .. } => ItemStage::Failed,
        }
    }

    pub fn step(&self) -> &'static str {
        let substage = match &self.data {
            StageData::Verifying {
                substage: VerifySubstage::Publish,
                ..
            } => Some("publish"),
            StageData::Verifying {
                substage: VerifySubstage::Gates,
                ..
            } => Some("gates"),
            StageData::Verifying {
                substage: VerifySubstage::Ci,
                ..
            } => Some("ci"),
            _ => None,
        };
        step_for_stage(self.stage().as_str(), substage)
    }

    pub fn is_revise_queued(&self) -> bool {
        self.fix_attempts > 0 && !self.previous_prs.is_empty() && self.revise_feedback.is_some()
    }

    pub fn all_run_ids(&self) -> Vec<String> {
        let mut runs: Vec<String> = Vec::new();
        for run in &self.previous_runs {
            if !run.is_empty() && !runs.iter().any(|existing| existing == run) {
                runs.push(run.clone());
            }
        }
        if let Some(active) = self.active_run()
            && !active.is_empty()
            && !runs.iter().any(|existing| existing == active)
        {
            runs.push(active.to_string());
        }
        runs
    }

    pub fn is_terminal(&self) -> bool {
        self.stage().is_terminal()
    }

    pub fn origin(&self) -> String {
        format!("issue:{}", self.issue.number)
    }

    pub fn work_key(&self) -> String {
        format!("issue:{}#{}", self.issue.repo, self.issue.number)
    }

    pub fn live_build_run(&self) -> Option<&str> {
        match &self.data {
            StageData::Building { run, .. } => run.as_deref(),
            StageData::Held { previous, .. } => match previous.as_ref() {
                HeldPreviousStage::Building { run, .. } => run.as_deref(),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn is_unpublished_build(&self) -> bool {
        match &self.data {
            StageData::Building { .. } => true,
            StageData::Held { previous, .. } => matches!(
                previous.as_ref(),
                HeldPreviousStage::Building {
                    run_confirmed_absent: false,
                    ..
                }
            ),
            _ => false,
        }
    }

    pub fn is_spec_pending(&self) -> bool {
        matches!(self.data, StageData::Building { run: None, .. })
            && matches!(
                self.spec_approval.as_ref().map(|s| s.state),
                Some(SpecApprovalState::Pending)
            )
    }

    pub fn has_spec_changes_requested(&self) -> bool {
        matches!(
            self.spec_approval.as_ref().map(|s| s.state),
            Some(SpecApprovalState::ChangesRequested)
        )
    }

    pub fn is_spec_changes_requested(&self) -> bool {
        matches!(self.data, StageData::Building { run: None, .. })
            && self.has_spec_changes_requested()
    }

    pub fn is_spec_blocking_build(&self) -> bool {
        self.is_spec_pending() || self.is_spec_changes_requested()
    }

    pub fn is_spec_approved(&self) -> bool {
        matches!(
            self.spec_approval.as_ref().map(|s| s.state),
            Some(SpecApprovalState::Approved)
        )
    }

    pub fn has_unconfirmed_build_run(&self) -> bool {
        if self.is_spec_blocking_build() {
            return false;
        }
        match &self.data {
            StageData::Building { run: None, .. } => true,
            StageData::Held { previous, .. } => matches!(
                previous.as_ref(),
                HeldPreviousStage::Building {
                    run: None,
                    run_confirmed_absent: false,
                    ..
                }
            ),
            _ => false,
        }
    }

    pub fn active_run(&self) -> Option<&str> {
        match &self.data {
            StageData::Building { run, .. } => run.as_deref(),
            StageData::Verifying { run, .. } | StageData::Ready { run, .. } => Some(run.as_str()),
            StageData::Held { previous, .. } => match previous.as_ref() {
                HeldPreviousStage::Building { run, .. } => run.as_deref(),
                HeldPreviousStage::Verifying { run, .. } | HeldPreviousStage::Ready { run, .. } => {
                    Some(run.as_str())
                }
            },
            _ => None,
        }
    }

    pub fn attached_pr(&self) -> Option<&PrRef> {
        match &self.data {
            StageData::Verifying { pr, .. } => pr.as_ref(),
            StageData::Ready { pr, .. } => Some(pr),
            StageData::Held { previous, .. } => match previous.as_ref() {
                HeldPreviousStage::Verifying { pr, .. } => pr.as_ref(),
                HeldPreviousStage::Ready { pr, .. } => Some(pr),
                HeldPreviousStage::Building { .. } => None,
            },
            _ => None,
        }
    }

    pub fn has_failed_after_merge(&self) -> bool {
        self.post_merge
            .as_ref()
            .is_some_and(|record| record.outcome.result == WatchResult::Failed)
    }

    pub fn is_auto_merge_eligible(&self) -> bool {
        let _ = self;
        false
    }

    pub fn violates_auto_merge_exclusion(&self) -> bool {
        if self.protected_touched {
            return true;
        }
        if self.trust == Some(TrustKind::Admitted) {
            return true;
        }
        matches!(
            &self.data,
            StageData::Held {
                reason: HeldReason::ProtectedPath,
                ..
            }
        )
    }
}
