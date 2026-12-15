use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCompactionPolicySummary {
    pub owner: String,
    pub source: String,
    pub inherited_from: Option<String>,
    pub threshold_percent: Option<u8>,
    pub threshold_tokens: Option<i64>,
    pub would_trigger: Option<bool>,
    pub auto_compact_count: u64,
    pub manual_compact_count: u64,
    pub total_compact_count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextUsageSummary {
    pub model: Option<String>,
    pub usage_status: String,
    pub used_tokens: Option<i64>,
    pub remaining_tokens: Option<i64>,
    pub context_window_tokens: Option<i64>,
    pub used_percent: Option<f64>,
    pub compaction: SessionCompactionPolicySummary,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageRow {
    #[serde(default)]
    pub af_run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub af_task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_state: Option<String>,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfTaskUsageRow {
    #[serde(default)]
    pub af_run: String,
    #[serde(default)]
    pub af_task: String,
    #[serde(default)]
    pub af_runs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub runs: i64,
    #[serde(default)]
    pub completed_runs: i64,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
    #[serde(default)]
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageSummary {
    #[serde(default)]
    pub total_runs: i64,
    #[serde(default)]
    pub completed_runs: i64,
    #[serde(default)]
    pub total_tasks: i64,
    #[serde(default)]
    pub completed_tasks: i64,
    #[serde(default)]
    pub total_tokens: i64,
    #[serde(default)]
    pub completed_run_tokens: i64,
    #[serde(default)]
    pub completed_task_tokens: i64,
    #[serde(default)]
    pub tokens_per_completed_run: Option<f64>,
    #[serde(default)]
    pub tokens_per_completed_task: Option<f64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub known_cost_usd: f64,
    #[serde(default)]
    pub cost_status: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub unpriced_turns: i64,
    #[serde(default)]
    pub turns: i64,
    #[serde(default)]
    pub sessions: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfRunUsageBreakdown {
    #[serde(default)]
    pub runs: Vec<AfRunUsageRow>,
    #[serde(default)]
    pub tasks: Vec<AfTaskUsageRow>,
    #[serde(default)]
    pub summary: AfRunUsageSummary,
}
