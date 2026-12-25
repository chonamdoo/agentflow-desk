use std::collections::{BTreeMap, BTreeSet};

use af_review_gate::policy::GatePolicy;
use serde::{Deserialize, Serialize};

use crate::metrics::shas_match;
use crate::state::{PrRef, Timestamp};

pub const HEALTH_FAILURE_STREAK: u32 = 3;
pub const HEALTH_MIN_INTERVAL_SECONDS: i64 = 60;
pub const HEALTH_MAX_GAP_SECONDS: i64 = 180;
pub const REVERT_LOOKUP_LIMIT: u32 = 3;

const MIGRATION_DIRECTORIES: [&str; 8] = [
    "migrations",
    "migration",
    "migrate",
    "alembic",
    "changelog",
    "changelogs",
    "flyway",
    "liquibase",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalSource {
    Ci,
    Deployment,
    Health,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalVerdict {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRun {
    pub id: u64,
    pub attempt: u32,
    pub status: String,
    pub conclusion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentStatus {
    pub id: u64,
    pub created_at: Timestamp,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    pub id: u64,
    pub created_at: Timestamp,
    pub environment: String,
    pub statuses: Option<Vec<DeploymentStatus>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthProgress {
    pub url: String,
    pub last_checked_at: Option<Timestamp>,
    pub consecutive_failures: u32,
    pub all_passed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalReading {
    pub verdict: SignalVerdict,
    pub read_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalReadings {
    pub ci: SignalReading,
    pub deployment: Option<SignalReading>,
    pub health: Option<SignalReading>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchResult {
    Watching,
    Passed,
    Unknown,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchOutcome {
    pub result: WatchResult,
    #[serde(default)]
    pub failed_signals: Vec<SignalSource>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_deployment_record: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanReason {
    RepoChanged,
    PreviousNotGreen,
    LaterMerge,
    MigrationChanged,
    ProtectedPath,
    IsRevert,
    MultiCommitRebase,
    GhUnavailable,
    GhPermission,
    Conflict,
    CreateFailed,
    RevertClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevertCheck {
    Pending,
    Exact,
    Different,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertPrRecord {
    pub number: u64,
    pub url: String,
    pub check: RevertCheck,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertCreation {
    pub called: bool,
    pub lookups: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostMergeRecord {
    #[serde(flatten)]
    pub outcome: WatchOutcome,
    pub since: Timestamp,
    pub until: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_reason: Option<HumanReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation: Option<RevertCreation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert: Option<RevertPrRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PrRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_seq: Option<u64>,
}

impl PostMergeRecord {
    pub fn watching(since: Timestamp, until: Timestamp, pr: Option<PrRef>) -> Self {
        Self {
            outcome: WatchOutcome {
                result: WatchResult::Watching,
                failed_signals: Vec::new(),
                no_deployment_record: false,
            },
            since,
            until,
            health: None,
            human_reason: None,
            creation: None,
            revert: None,
            pr,
            resume_seq: None,
        }
    }

    pub fn resumed_after_failure(&self, resume_seq: u64) -> bool {
        self.outcome.result == WatchResult::Failed && resume_seq > self.resume_seq.unwrap_or(0)
    }

    pub fn is_revert_ready(&self) -> bool {
        self.outcome.result == WatchResult::Failed
            && self.human_reason.is_none()
            && self
                .revert
                .as_ref()
                .is_some_and(|revert| revert.check == RevertCheck::Exact)
    }

    pub fn has_unlinked_call(&self) -> bool {
        self.revert.is_none() && self.creation.is_some_and(|creation| creation.called)
    }

    pub(crate) fn ask_human(&mut self, reason: HumanReason) -> bool {
        if self.human_reason.is_some() {
            return false;
        }
        self.human_reason = Some(reason);
        if let Some(revert) = self.revert.as_mut() {
            revert.check = RevertCheck::Pending;
            revert.base_sha = None;
            revert.head_sha = None;
        }
        true
    }

    pub(crate) fn intend_revert(&mut self) -> bool {
        let allowed =
            self.human_reason.is_none() && self.creation.is_none() && self.revert.is_none();
        if allowed {
            self.creation = Some(RevertCreation::default());
        }
        allowed
    }

    pub(crate) fn call_revert(&mut self) -> bool {
        if self.human_reason.is_some() || self.revert.is_some() {
            return false;
        }
        match self.creation.as_mut() {
            Some(creation) if !creation.called => {
                creation.called = true;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn refuse_revert(&mut self, reason: HumanReason) -> bool {
        if !self.has_unlinked_call() || !self.ask_human(reason) {
            return false;
        }
        if let Some(creation) = self.creation.as_mut() {
            creation.called = false;
        }
        true
    }

    pub(crate) fn miss_revert(&mut self) -> bool {
        if !self.has_unlinked_call() || self.human_reason.is_some() {
            return false;
        }
        let lookups = self.creation.as_mut().map_or(0, |creation| {
            creation.lookups = creation.lookups.saturating_add(1);
            creation.lookups
        });
        lookups < REVERT_LOOKUP_LIMIT || self.ask_human(HumanReason::CreateFailed)
    }

    pub(crate) fn link_revert(&mut self, number: u64, url: String) -> bool {
        let searching = self
            .creation
            .is_some_and(|creation| creation.called || self.human_reason.is_none());
        if self.revert.is_some() || !searching {
            return false;
        }
        self.human_reason = None;
        self.revert = Some(RevertPrRecord {
            number,
            url,
            check: RevertCheck::Pending,
            base_sha: None,
            head_sha: None,
        });
        true
    }

    pub(crate) fn compare_linked_revert(
        &mut self,
        check: RevertCheck,
        base_sha: Option<String>,
        head_sha: Option<String>,
    ) -> bool {
        let compared = base_sha.is_some() && head_sha.is_some();
        let Some(revert) = self
            .revert
            .as_mut()
            .filter(|_| compared || check == RevertCheck::Pending)
        else {
            return false;
        };
        revert.check = check;
        revert.base_sha = base_sha;
        revert.head_sha = head_sha;
        self.human_reason = None;
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreviousPath {
    NotRenamed,
    Renamed(String),
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChangedFile {
    pub path: String,
    pub previous_path: PreviousPath,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    pub mode: String,
    pub object_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeListing {
    pub truncated: bool,
    pub files: BTreeMap<String, TreeFile>,
}

#[derive(Debug, Clone, Copy)]
pub struct PullRequestFacts<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub changed_files: usize,
    pub commits: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct MergeCommitFacts<'a> {
    pub message: &'a str,
    pub parents: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct MergeEvidence<'a> {
    pub pull_request: Option<PullRequestFacts<'a>>,
    pub pull_request_files: Option<&'a [ChangedFile]>,
    pub pull_request_commit_messages: Option<&'a [String]>,
    pub merge_commit: Option<MergeCommitFacts<'a>>,
    pub merge_commit_files: Option<&'a [ChangedFile]>,
}

#[derive(Debug, Clone, Copy)]
pub struct RevertFacts<'a> {
    pub same_repository: bool,
    pub failed_signals: &'a [SignalSource],
    pub previous_ci: SignalVerdict,
    pub previous_deployment: SignalVerdict,
    pub merge_sha: &'a str,
    pub base_tip_sha: Option<&'a str>,
    pub evidence: MergeEvidence<'a>,
    pub merge_tree: Option<&'a TreeListing>,
    pub migration_paths: Option<&'a [String]>,
    pub protected_policy: Option<&'a GatePolicy>,
}

#[derive(Debug, Clone, Copy)]
pub struct RevertComparison<'a> {
    pub mergeable: Option<&'a str>,
    pub evidence: MergeEvidence<'a>,
    pub merge: Option<&'a TreeListing>,
    pub first_parent: Option<&'a TreeListing>,
    pub base_tip: Option<&'a TreeListing>,
    pub head: Option<&'a TreeListing>,
}

fn combine_verdicts(verdicts: &[SignalVerdict]) -> SignalVerdict {
    if verdicts.contains(&SignalVerdict::Fail) {
        SignalVerdict::Fail
    } else if verdicts.is_empty() || verdicts.contains(&SignalVerdict::Unknown) {
        SignalVerdict::Unknown
    } else {
        SignalVerdict::Pass
    }
}

pub fn judge_ci(runs: Option<&[WorkflowRun]>, requested_limit: usize) -> SignalVerdict {
    let Some(runs) = runs else {
        return SignalVerdict::Unknown;
    };
    let conclusions: Vec<Option<&str>> = runs
        .iter()
        .filter(|run| {
            !runs
                .iter()
                .any(|other| other.id == run.id && other.attempt > run.attempt)
        })
        .map(|run| {
            run.conclusion
                .as_deref()
                .filter(|_| run.status == "completed")
        })
        .collect();
    if conclusions.contains(&Some("failure")) {
        return SignalVerdict::Fail;
    }
    let all_passing = conclusions.iter().all(|conclusion| {
        matches!(
            conclusion,
            Some("success") | Some("neutral") | Some("skipped")
        )
    });
    if runs.len() < requested_limit && all_passing && conclusions.contains(&Some("success")) {
        SignalVerdict::Pass
    } else {
        SignalVerdict::Unknown
    }
}

pub fn newest_deployment<'a>(
    environment: &str,
    deployments: &'a [Deployment],
) -> Option<&'a Deployment> {
    deployments
        .iter()
        .filter(|deployment| deployment.environment == environment)
        .max_by_key(|deployment| (deployment.created_at, deployment.id))
}

pub fn judge_deployments(
    environments: &[String],
    deployments: Option<&[Deployment]>,
) -> SignalVerdict {
    let Some(deployments) = deployments else {
        return SignalVerdict::Unknown;
    };
    let verdicts: Vec<SignalVerdict> = environments
        .iter()
        .map(|environment| {
            let state = newest_deployment(environment, deployments)
                .and_then(|deployment| deployment.statuses.as_ref())
                .and_then(|statuses| {
                    statuses
                        .iter()
                        .max_by_key(|status| (status.created_at, status.id))
                })
                .map(|status| status.state.as_str());
            match state {
                Some("success") => SignalVerdict::Pass,
                Some("failure" | "error") => SignalVerdict::Fail,
                _ => SignalVerdict::Unknown,
            }
        })
        .collect();
    combine_verdicts(&verdicts)
}

pub fn commit_has_no_deployment(
    environments: &[String],
    deployments: Option<&[Deployment]>,
) -> bool {
    !environments.is_empty()
        && deployments.is_some_and(|listed| {
            environments
                .iter()
                .all(|environment| newest_deployment(environment, listed).is_none())
        })
}

impl HealthProgress {
    pub fn start(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            last_checked_at: None,
            consecutive_failures: 0,
            all_passed: true,
        }
    }

    pub fn is_due(&self, at: Timestamp) -> bool {
        self.last_checked_at
            .is_none_or(|last| !(0..HEALTH_MIN_INTERVAL_SECONDS).contains(&at.saturating_sub(last)))
    }

    pub fn record(&self, since: Timestamp, url: &str, status: Option<u16>, at: Timestamp) -> Self {
        let elapsed = at.saturating_sub(self.last_checked_at.unwrap_or(since));
        let continuous = self.url == url && (0..=HEALTH_MAX_GAP_SECONDS).contains(&elapsed);
        let streak = if continuous {
            self.consecutive_failures
        } else {
            0
        };
        Self {
            url: url.to_string(),
            last_checked_at: Some(at),
            consecutive_failures: match status {
                Some(500..=599) => streak.saturating_add(1),
                _ => 0,
            },
            all_passed: self.all_passed && continuous && matches!(status, Some(200..=299)),
        }
    }

    pub fn reading(&self, until: Timestamp) -> SignalReading {
        let reached_deadline = self.last_checked_at.is_some_and(|at| at >= until);
        let verdict = if self.consecutive_failures >= HEALTH_FAILURE_STREAK {
            SignalVerdict::Fail
        } else if self.all_passed && reached_deadline {
            SignalVerdict::Pass
        } else {
            SignalVerdict::Unknown
        };
        SignalReading {
            verdict,
            read_at: self.last_checked_at,
        }
    }
}

impl WatchOutcome {
    pub fn source(&self) -> Option<SignalSource> {
        self.failed_signals.first().copied()
    }
}

pub fn decide_watch(readings: &SignalReadings, until: Timestamp) -> WatchOutcome {
    let enabled: Vec<(SignalSource, SignalReading)> = [
        (SignalSource::Ci, Some(readings.ci)),
        (SignalSource::Deployment, readings.deployment),
        (SignalSource::Health, readings.health),
    ]
    .into_iter()
    .filter_map(|(source, reading)| reading.map(|reading| (source, reading)))
    .collect();
    let verdicts: Vec<SignalVerdict> = enabled.iter().map(|(_, reading)| reading.verdict).collect();
    let final_read_done = enabled
        .iter()
        .all(|(_, reading)| reading.read_at.is_some_and(|at| at >= until));
    let result = match combine_verdicts(&verdicts) {
        SignalVerdict::Pass => WatchResult::Passed,
        SignalVerdict::Fail => WatchResult::Failed,
        SignalVerdict::Unknown if final_read_done => WatchResult::Unknown,
        SignalVerdict::Unknown => WatchResult::Watching,
    };
    WatchOutcome {
        result,
        failed_signals: enabled
            .into_iter()
            .filter(|(_, reading)| reading.verdict == SignalVerdict::Fail)
            .map(|(source, _)| source)
            .collect(),
        no_deployment_record: false,
    }
}

pub fn check_revert_conditions(facts: &RevertFacts<'_>) -> Result<(), HumanReason> {
    let files = facts.evidence.complete_pull_request_files();
    [
        (facts.same_repository, HumanReason::RepoChanged),
        (previous_was_green(facts), HumanReason::PreviousNotGreen),
        (
            facts
                .base_tip_sha
                .is_some_and(|tip| shas_match(tip, facts.merge_sha)),
            HumanReason::LaterMerge,
        ),
        (
            files.is_some_and(|files| leaves_migrations_alone(facts, files)),
            HumanReason::MigrationChanged,
        ),
        (
            files
                .zip(facts.protected_policy)
                .is_some_and(|(files, policy)| {
                    !changed_paths(files).any(|path| policy.is_policy_path(path))
                }),
            HumanReason::ProtectedPath,
        ),
        (facts.evidence.has_no_revert_mark(), HumanReason::IsRevert),
        (
            facts.evidence.proves_single_change(),
            HumanReason::MultiCommitRebase,
        ),
    ]
    .into_iter()
    .find(|(holds, _)| !holds)
    .map_or(Ok(()), |(_, reason)| Err(reason))
}

fn previous_was_green(facts: &RevertFacts<'_>) -> bool {
    let verdicts: Vec<SignalVerdict> = facts
        .failed_signals
        .iter()
        .map(|source| match source {
            SignalSource::Ci => facts.previous_ci,
            SignalSource::Deployment => facts.previous_deployment,
            SignalSource::Health => SignalVerdict::Unknown,
        })
        .collect();
    combine_verdicts(&verdicts) == SignalVerdict::Pass
}

fn changed_paths(files: &[ChangedFile]) -> impl Iterator<Item = &str> {
    files.iter().flat_map(|file| {
        let previous = match &file.previous_path {
            PreviousPath::Renamed(path) => Some(path.as_str()),
            PreviousPath::NotRenamed | PreviousPath::Unread => None,
        };
        std::iter::once(file.path.as_str()).chain(previous)
    })
}

fn is_migration_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let (directories, name) = lower.rsplit_once('/').unwrap_or(("", &lower));
    directories
        .split('/')
        .any(|directory| MIGRATION_DIRECTORIES.contains(&directory))
        || name.ends_with(".sql")
        || name.ends_with(".prisma")
        || name == "schema.rb"
}

fn leaves_migrations_alone(facts: &RevertFacts<'_>, files: &[ChangedFile]) -> bool {
    let declared = GatePolicy {
        policy_paths: facts
            .migration_paths
            .unwrap_or_default()
            .iter()
            .map(|glob| glob.trim().to_string())
            .collect(),
        ..GatePolicy::default()
    };
    let layout_known = facts.migration_paths.is_some()
        || facts.merge_tree.is_some_and(|tree| {
            !tree.truncated && tree.files.keys().any(|path| is_migration_path(path))
        });
    layout_known
        && !changed_paths(files)
            .any(|path| is_migration_path(path) || declared.is_policy_path(path))
}

fn tokens_after<'a>(text: &'a str, marker: &'a str) -> impl Iterator<Item = &'a str> {
    text.split(marker)
        .skip(1)
        .filter_map(|rest| rest.split_whitespace().next())
}

fn is_pull_request_reference(token: &str) -> bool {
    token.split_once('#').is_some_and(|(repo, number)| {
        number.starts_with(|c: char| c.is_ascii_digit())
            && (repo.is_empty()
                || repo
                    .split_once('/')
                    .is_some_and(|(owner, name)| !owner.is_empty() && !name.is_empty()))
    })
}

fn names_reverted_commit(message: &str) -> bool {
    tokens_after(&message.to_ascii_lowercase(), "this reverts commit")
        .any(|token| token.chars().take_while(char::is_ascii_hexdigit).count() >= 7)
}

fn headline(message: &str) -> &str {
    message.trim_start().lines().next().unwrap_or("").trim_end()
}

impl<'a> MergeEvidence<'a> {
    fn complete_pull_request_files(&self) -> Option<&'a [ChangedFile]> {
        let expected = self.pull_request?.changed_files;
        self.pull_request_files.filter(|files| {
            let distinct: BTreeSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
            files.len() == expected
                && distinct.len() == expected
                && !files
                    .iter()
                    .any(|file| file.previous_path == PreviousPath::Unread)
        })
    }

    fn complete_commit_messages(&self) -> Option<&'a [String]> {
        let expected = self.pull_request?.commits;
        self.pull_request_commit_messages
            .filter(|messages| !messages.is_empty() && messages.len() == expected)
    }

    fn has_no_revert_mark(&self) -> bool {
        let (Some(pull_request), Some(messages), Some(merge_commit)) = (
            self.pull_request,
            self.complete_commit_messages(),
            self.merge_commit,
        ) else {
            return false;
        };
        let body = pull_request.body.to_ascii_lowercase();
        !pull_request
            .title
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("revert")
            && !body.contains("<!-- afdesk-revert:")
            && !tokens_after(&body, "reverts").any(is_pull_request_reference)
            && !messages
                .iter()
                .map(String::as_str)
                .chain([merge_commit.message])
                .any(names_reverted_commit)
    }

    fn proves_single_change(&self) -> bool {
        let (Some(pull_request), Some(merge_commit)) = (self.pull_request, self.merge_commit)
        else {
            return false;
        };
        if merge_commit.parents == 1 && pull_request.commits == 1 {
            return true;
        }
        let merge_headline = headline(merge_commit.message);
        let is_new_commit = !merge_headline.is_empty()
            && self.complete_commit_messages().is_some_and(|messages| {
                !messages
                    .iter()
                    .any(|message| headline(message) == merge_headline)
            });
        is_new_commit
            && match merge_commit.parents {
                1 => self.merge_carries_every_file(),
                2 => true,
                _ => false,
            }
    }

    fn merge_carries_every_file(&self) -> bool {
        self.complete_pull_request_files()
            .zip(self.merge_commit_files)
            .is_some_and(|(whole, merged)| {
                whole.len() == merged.len()
                    && whole.iter().collect::<BTreeSet<_>>()
                        == merged.iter().collect::<BTreeSet<_>>()
            })
    }
}

pub fn compare_revert(input: &RevertComparison<'_>) -> RevertCheck {
    match input.mergeable {
        Some("CONFLICTING") => return RevertCheck::Conflict,
        Some("MERGEABLE") => {}
        _ => return RevertCheck::Pending,
    }
    if !input.evidence.proves_single_change() {
        return RevertCheck::Pending;
    }
    let (Some(merge), Some(first_parent), Some(base_tip), Some(head)) =
        (input.merge, input.first_parent, input.base_tip, input.head)
    else {
        return RevertCheck::Pending;
    };
    let listings = [merge, first_parent, base_tip, head];
    if listings.iter().any(|listing| listing.truncated) {
        return RevertCheck::Pending;
    }
    let paths: BTreeSet<&String> = listings
        .iter()
        .flat_map(|listing| listing.files.keys())
        .collect();
    let mut exact = true;
    for path in paths {
        let merged = merge.files.get(path);
        let before = first_parent.files.get(path);
        let current = base_tip.files.get(path);
        let expected = if merged == before {
            current
        } else if current == merged {
            before
        } else {
            return RevertCheck::Pending;
        };
        exact &= head.files.get(path) == expected;
    }
    if exact {
        RevertCheck::Exact
    } else {
        RevertCheck::Different
    }
}
