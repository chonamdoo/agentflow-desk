use serde::{Deserialize, Serialize};

pub const HEALTH_STUDIO_MAX_HILL_ROUNDS: u32 = 3;
pub const HEALTH_STUDIO_DEFAULT_WINDOW_DAYS: u32 = 7;
pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(|v| v.trim() == "1").unwrap_or(false)
}

pub fn is_oncall_repro_disabled() -> bool {
    let val = std::env::var(CLASS_B_OFF_ENV).ok();
    is_class_b_off_value(val.as_deref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotHealthStatusDto {
    Healthy,
    Degraded,
    Failing,
    Idle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotHealthEntryDto {
    pub bot_id: String,
    pub slug: String,
    pub display_name: String,
    pub state: String,
    pub pinned_skill_count: usize,
    pub total_assistant_messages: u64,
    pub done_count: u64,
    pub failed_count: u64,
    pub open_count: u64,
    pub success_rate: Option<f64>,
    pub usage_turns: u64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_hit_ratio: Option<f64>,
    pub estimated_cost_usd: f64,
    pub health_status: BotHealthStatusDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillHealthEntryDto {
    pub skill_id: String,
    pub pinned_bot_count: usize,
    pub bundled_present: bool,
    pub active_bots: Vec<String>,
    pub healthy_bots: usize,
    pub failing_bots: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "activationCount"
    )]
    pub sample_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillHealthTotalsDto {
    pub window_days: u32,
    pub total_bots: usize,
    pub healthy_bots: usize,
    pub degraded_bots: usize,
    pub failing_bots: usize,
    pub idle_bots: usize,
    pub total_pinned_skills: usize,
    pub open_orphaned_messages: u64,
    pub overall_cache_hit_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillHealthSummaryDto {
    pub schema_version: String,
    pub generated_at: String,
    pub window_days: u32,
    pub bundled_skill_count: usize,
    pub summary: BotSkillHealthTotalsDto,
    pub bots: Vec<BotHealthEntryDto>,
    pub skills: Vec<SkillHealthEntryDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproSurfaceDto {
    Web,
    Gpui,
    Ios,
    Android,
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentSeverityDto {
    Critical,
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReproApprovalStatusDto {
    AwaitingOwnerApproval,
    ApprovedForSandbox,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedIncidentSignalsDto {
    pub http_statuses: Vec<u16>,
    pub error_classes: Vec<String>,
    pub routes: Vec<String>,
    pub selectors: Vec<String>,
    pub candidate_refs: Vec<String>,
    pub feature_map_journeys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproStepSpecDto {
    pub step_index: usize,
    pub id: String,
    pub title: String,
    pub tool: String,
    pub target_ref: Option<String>,
    pub action_summary: String,
    pub read_only: bool,
    pub requires_approval: bool,
    pub max_duration_sec: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReproEvidenceReceiptDto {
    pub spec_sha256: String,
    pub redaction_applied: bool,
    pub redacted_field_count: usize,
    pub paid_llm_calls: u32,
    pub auto_mutate: bool,
    pub not_af_run_done: bool,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproPlanDto {
    pub schema_version: String,
    pub plan_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub title: String,
    pub incident_summary: String,
    pub surface: ReproSurfaceDto,
    pub severity: IncidentSeverityDto,
    pub baseline_ref: String,
    pub target_ref: String,
    pub affected_route: Option<String>,
    pub target_url: Option<String>,
    pub execution_mode: String,
    pub approval_status: ReproApprovalStatusDto,
    pub decision_actor: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<String>,
    pub signals: ParsedIncidentSignalsDto,
    pub steps: Vec<ReproStepSpecDto>,
    pub evidence_receipt: ReproEvidenceReceiptDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproRunsResponseDto {
    pub schema_version: String,
    pub generated_at: String,
    pub total: usize,
    pub awaiting_approval: usize,
    pub approved: usize,
    pub rejected: usize,
    pub runs: Vec<OncallReproPlanDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOncallReproPlanRequest {
    pub title: String,
    pub incident_summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_log: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<ReproSurfaceDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected_route: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OncallReproPlanEnvelope {
    pub plan: OncallReproPlanDto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRoundSummaryDto {
    pub round_number: u32,
    pub candidate_label: String,
    pub incumbent_score: f64,
    pub candidate_score: f64,
    pub score_delta: f64,
    pub accepted: bool,
    pub reason: String,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunSummaryDto {
    pub run_id: String,
    pub skill_id: String,
    pub skill_version: String,
    pub verdict: String,
    pub baseline_score: f64,
    pub best_score: f64,
    pub skill_lift: f64,
    pub rounds_executed: u32,
    pub max_rounds: u32,
    pub hard_max_rounds_cap: u32,
    pub cumulative_rounds_used: u32,
    pub paid_llm_calls: u32,
    pub benchmark_sha256: Option<String>,
    pub blind_ab_winner: Option<String>,
    pub requires_owner_approval_to_swap_pin: bool,
    pub updated_at: Option<String>,
    pub rounds: Vec<HillClimbRoundSummaryDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HillClimbRunsResponseDto {
    pub schema_version: String,
    pub generated_at: String,
    pub hard_max_rounds_cap: u32,
    pub offline_layer_zero_default: bool,
    pub total_runs: usize,
    pub passing_runs: usize,
    pub escalated_runs: usize,
    pub runs: Vec<HillClimbRunSummaryDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartHillClimbRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmark_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seal_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub traces_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidate_paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_rounds: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartHillClimbResponse {
    pub run: HillClimbRunSummaryDto,
    pub exit_code: i32,
}

pub fn normalize_hill_climb_verdict(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "pass" => "PASS".to_string(),
        "escalate_step_back" => "ESCALATE_STEP_BACK".to_string(),
        "blocked_arch_or_ci_gap" | "blocked_arch_gap" => "BLOCKED_ARCH_GAP".to_string(),
        "benchmark_tampered" => "BENCHMARK_TAMPERED".to_string(),
        "budget_exceeded" => "BUDGET_EXCEEDED".to_string(),
        "improved" => "IMPROVED".to_string(),
        "discarded" => "DISCARDED".to_string(),
        _ => trimmed.to_string(),
    }
}

impl HillClimbRunSummaryDto {
    pub fn normalized_verdict(&self) -> String {
        normalize_hill_climb_verdict(&self.verdict)
    }

    pub fn has_positive_lift(&self) -> bool {
        self.skill_lift.is_finite() && self.skill_lift > 0.0
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealthStudioSnapshot {
    pub health_summary: Option<BotSkillHealthSummaryDto>,
    pub health_error: Option<String>,
    pub repro_runs: Option<OncallReproRunsResponseDto>,
    pub repro_error: Option<String>,
    pub hill_climb_runs: Option<HillClimbRunsResponseDto>,
    pub hill_climb_error: Option<String>,
}
