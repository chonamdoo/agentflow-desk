pub const SCHEMA_VERSION: &str = "skill-eval-loop/1";
pub const RECEIPT_SCHEMA_VERSION: &str = "skill-eval-layer2-receipt/1";
pub const PROMOTE_TICKET_SCHEMA_VERSION: &str = "skill-eval-promote-rule/1";
pub const LEDGER_SCHEMA_VERSION: &str = "skill-eval-rounds-ledger/1";

pub const MAX_HILL_ROUNDS: usize = 3;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE_ERROR: i32 = 2;
pub const EXIT_ESCALATE_STEP_BACK: i32 = 3;
pub const EXIT_ARCH_OR_CI_GAP: i32 = 4;
pub const EXIT_BENCHMARK_TAMPERED: i32 = 5;
pub const EXIT_BUDGET_EXCEEDED: i32 = 6;
pub const EXIT_REVERTED_OVERFIT: i32 = 7;

pub const SIGNAL_TRIGGER_MISS: &str = "trigger_miss";
pub const SIGNAL_CONTRACT_VIOLATION: &str = "contract_violation";
pub const SIGNAL_SAFETY_OR_SECRET_LEAK: &str = "safety_or_secret_leak";
pub const SIGNAL_OUTPUT_QUALITY_GAP: &str = "output_quality_gap";

pub const FAILURE_SIGNALS: [&str; 4] = [
    SIGNAL_TRIGGER_MISS,
    SIGNAL_CONTRACT_VIOLATION,
    SIGNAL_SAFETY_OR_SECRET_LEAK,
    SIGNAL_OUTPUT_QUALITY_GAP,
];

pub const TAXONOMY_SKILL_CLARITY_GAP: &str = "skill_clarity_gap";
pub const TAXONOMY_MISSING_REFERENCE: &str = "missing_reference";
pub const TAXONOMY_EVAL_RUBRIC_DEFECT: &str = "eval_rubric_defect";
pub const TAXONOMY_ARCH_OR_CI_GAP: &str = "arch_or_ci_gap";

pub const TAXONOMY_CLASSES: [&str; 4] = [
    TAXONOMY_SKILL_CLARITY_GAP,
    TAXONOMY_MISSING_REFERENCE,
    TAXONOMY_EVAL_RUBRIC_DEFECT,
    TAXONOMY_ARCH_OR_CI_GAP,
];

pub const VERDICT_PASS: &str = "pass";
pub const VERDICT_ESCALATE_STEP_BACK: &str = "escalate_step_back";
pub const VERDICT_BLOCKED_ARCH_GAP: &str = "blocked_arch_or_ci_gap";
pub const VERDICT_BENCHMARK_TAMPERED: &str = "benchmark_tampered";
pub const VERDICT_BUDGET_EXCEEDED: &str = "budget_exceeded";
pub const VERDICT_REVERTED_OVERFIT: &str = "reverted_overfit";

pub const MIN_DESCRIPTION_CHARS: usize = 24;
pub const MAX_DESCRIPTION_CHARS: usize = 1024;
pub const MIN_BODY_CHARS: usize = 120;
pub const MAX_SKILL_MD_BYTES: usize = 32768;
pub const MAX_SKILL_MD_LINES: usize = 600;

pub const DEFAULT_MAX_COST_RATIO: f64 = 1.10;
pub const DEFAULT_NOISE_FLOOR_MULTIPLIER: f64 = 1.0;
pub const DEFAULT_MIN_HOLDOUT_CASES: usize = 10;
pub const DEFAULT_STALL_THRESHOLD: usize = 2;
pub const SATURATION_PASS_RATE_THRESHOLD: f64 = 0.95;

pub const REASON_COST_PARITY_OK: &str = "within_cost_parity";
pub const REASON_COST_PARITY_EXCEEDED: &str = "cost_parity_exceeded";
pub const REASON_COST_PARITY_DATA_MISSING: &str = "cost_parity_data_missing";
pub const REASON_COST_PARITY_INVALID_INPUT: &str = "cost_parity_invalid_input";
pub const REASON_NOISE_FLOOR_OK: &str = "above_noise_floor";
pub const REASON_BELOW_NOISE_FLOOR: &str = "below_noise_floor";
pub const REASON_NOISE_FLOOR_INSUFFICIENT_TRIALS: &str = "noise_floor_insufficient_trials";
pub const REASON_NOISE_FLOOR_INVALID_INPUT: &str = "noise_floor_invalid_input";

pub const REASON_GRADER_CONSISTENT: &str = "grader_consistent";
pub const REASON_GRADER_INCONSISTENT: &str = "grader_inconsistent";
pub const REASON_GRADER_EMPTY: &str = "grader_empty";
pub const REASON_REGRADE_NOT_PROVIDED: &str = "regrade_not_provided";

pub const BUCKET_INFRA_NOISE: &str = "infra_noise";
pub const BUCKET_MODEL_QUALITY: &str = "model_quality";

pub const WARNING_SATURATED_SHIFT_TO_COST_LATENCY: &str = "saturated_shift_to_cost_latency";
pub const RECOMMENDATION_SHIFT_TO_COST_LATENCY: &str = "shift_optimization_to_cost_and_latency";

pub const REASON_OVERFIT_NONE: &str = "no_overfit_detected";
pub const REASON_OVERFIT_REVERTED: &str = "reverted_overfit";
pub const REASON_OVERFIT_INVALID_INPUT: &str = "overfit_invalid_input";

pub const STALL_ROOT_CAUSE_GRADER_INCONSISTENT: &str = "grader_inconsistent";
pub const STALL_ROOT_CAUSE_INFRA_NOISE: &str = "infra_noise";
pub const STALL_ROOT_CAUSE_SATURATION: &str = "saturation";
pub const STALL_ROOT_CAUSE_STALE_MODEL_PRIOR: &str = "stale_model_prior";
pub const STALL_ROOT_CAUSE_UNEXPLAINED: &str = "unexplained";
