#![forbid(unsafe_code)]

pub mod checks;
pub mod events;
pub mod limits;
pub mod metrics;
pub mod plan;
pub mod regression;
pub mod state;
pub mod vision;

pub use checks::{
    CiCheckConclusion, CiCheckRun, CiSnapshot, DiffIntegrity, GatePolicy, ReviewManifest,
    build_protected_path_policy, build_protected_path_policy_with_vision, check_protected_paths,
    classify_by_labels, counts_as_consecutive_failure, evaluate_ci, evaluate_gates,
    evaluate_gates_with_manifest, evaluate_gates_with_vision,
    evaluate_gates_with_vision_and_manifest, is_issue_eligible_for_intake, is_protected_path,
    is_protected_path_with_vision, is_transient_start_code, is_trusted_author, sort_queued_items,
};
pub use events::{
    BoardRunCheck, BoardRunObs, CiStatus, ItemEvent, Rejected, RunDesired, RunEndOutcome,
    SpecDecision, WaitingKind, admit_issue, next,
};
pub use limits::{
    AUTO_MERGE_UNAVAILABLE_MESSAGE, AutonomyMode, DEFAULT_CI_GRACE_SECONDS,
    DEFAULT_CONSECUTIVE_FAILURE_LIMIT, DEFAULT_INTAKE_BATCH_LIMIT, DEFAULT_MAIN_CI_WATCH_SECONDS,
    DEFAULT_MAX_CONCURRENT_BUILDS, DEFAULT_MAX_OPEN_PRS, DEFAULT_MAX_REVIEWABLE_FILES,
    DEFAULT_MAX_REVIEWABLE_LINES, DEFAULT_PROTECTED_PATHS, FACTORY_INTAKE_LABEL, FactoryLimits,
    FactoryLimitsInputError, KNOWN_FACTORY_LIMIT_KEYS, LimitValidationError, PUBLISH_MAX_ATTEMPTS,
    PostMergeWatch, filter_known_factory_limit_keys, validate_factory_limits_json,
    validate_limits_for_mode,
};
pub use metrics::{
    EventRecord, FactoryMetrics, ItemCostRecord, MIN_SHA_PREFIX_LEN, MergedCommit, MetricsExtras,
    REVERT_WINDOW_SECONDS, RevertCommit, compute_metrics, compute_metrics_with_extras,
    parse_reverted_sha_from_commit_message, parse_reverted_shas_from_commit_message, shas_match,
};
pub use plan::{
    AbortCause, Effect, InboxKind, InboxPriority, LoopPhase, LoopState, Observations, PauseReason,
    PrObs, StopReason, desired_inbox, plan,
};
pub use regression::{
    ChangedFile, Deployment, DeploymentStatus, HEALTH_FAILURE_STREAK, HEALTH_MAX_GAP_SECONDS,
    HEALTH_MIN_INTERVAL_SECONDS, HealthProgress, HumanReason, MergeCommitFacts, MergeEvidence,
    PostMergeRecord, PreviousPath, PullRequestFacts, REVERT_LOOKUP_LIMIT, RevertCheck,
    RevertComparison, RevertCreation, RevertFacts, RevertPrRecord, SignalReading, SignalReadings,
    SignalSource, SignalVerdict, TreeFile, TreeListing, WatchOutcome, WatchResult, WorkflowRun,
    check_revert_conditions, commit_has_no_deployment, compare_revert, decide_watch, judge_ci,
    judge_deployments, newest_deployment,
};
pub use state::{
    GateReport, HeldPreviousStage, HeldReason, IssueRef, ItemStage, ItemState, LocalDay, PrRef,
    RejectedReason, SpecApprovalRecord, SpecApprovalState, StageData, Timestamp, TrustKind,
    VerifySubstage, WorkType,
};
pub use vision::{
    MAX_PROTECTED_GLOB_LEN, MAX_PROTECTED_GLOB_SEGMENTS, MAX_PROTECTED_GLOB_WILDCARDS,
    MAX_VISION_MARKDOWN_BYTES, MAX_VISION_PROTECTED_PATHS, VisionProtectedPathError,
    is_protected_paths_heading, merge_protected_paths_into_limits, merge_vision_protected_paths,
    parse_vision_protected_paths,
};
