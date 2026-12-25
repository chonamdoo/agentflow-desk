use std::fmt;

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

pub const DEFAULT_MAX_CONCURRENT_BUILDS: u32 = 1;
pub const DEFAULT_MAX_OPEN_PRS: u32 = 2;
pub const DEFAULT_CONSECUTIVE_FAILURE_LIMIT: u32 = 3;
pub const DEFAULT_MAX_REVIEWABLE_LINES: u32 = 1_000;
pub const DEFAULT_MAX_REVIEWABLE_FILES: u32 = 50;
pub const DEFAULT_INTAKE_BATCH_LIMIT: u32 = 3;
pub const DEFAULT_CI_GRACE_SECONDS: u64 = 600;
pub const DEFAULT_MAIN_CI_WATCH_SECONDS: u64 = 7_200;
pub const FACTORY_INTAKE_LABEL: &str = "af-factory";
pub const PUBLISH_MAX_ATTEMPTS: u8 = 3;

pub const DEFAULT_PROTECTED_PATHS: [&str; 3] = [".agent-flow/**", ".github/**", "LICENSE*"];

pub const AUTO_MERGE_UNAVAILABLE_MESSAGE: &str = "Auto-merge is not available in this factory.";

pub const KNOWN_FACTORY_LIMIT_KEYS: [&str; 15] = [
    "maxConcurrentBuilds",
    "maxOpenPrs",
    "dailyBudgetUsd",
    "itemBudgetUsd",
    "consecutiveFailureLimit",
    "maxReviewableLines",
    "maxReviewableFiles",
    "protectedPaths",
    "trustedAuthors",
    "intakeBatchLimit",
    "ciGraceSeconds",
    "mainCiWatchSeconds",
    "autoMerge",
    "specApproval",
    "postMergeWatch",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    Manual,
    #[default]
    Assisted,
    SoftwareFactory,
    DarkFactory,
}

impl AutonomyMode {
    pub fn is_autonomous_factory(self) -> bool {
        matches!(self, Self::SoftwareFactory | Self::DarkFactory)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct PostMergeWatch {
    pub enabled: bool,
    pub environments: Vec<String>,
    pub health_url: Option<String>,
    pub migration_paths: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredPostMergeWatch {
    Known(PostMergeWatch),
    Unreadable(IgnoredAny),
}

fn post_merge_watch_or_off<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<PostMergeWatch, D::Error> {
    Ok(match StoredPostMergeWatch::deserialize(deserializer)? {
        StoredPostMergeWatch::Known(watch) => watch,
        StoredPostMergeWatch::Unreadable(_) => PostMergeWatch::default(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryLimits {
    #[serde(default = "default_max_concurrent_builds")]
    pub max_concurrent_builds: u32,
    #[serde(default = "default_max_open_prs")]
    pub max_open_prs: u32,
    #[serde(default)]
    pub daily_budget_usd: Option<f64>,
    #[serde(default)]
    pub item_budget_usd: Option<f64>,
    #[serde(default = "default_consecutive_failure_limit")]
    pub consecutive_failure_limit: u32,
    #[serde(default = "default_max_reviewable_lines")]
    pub max_reviewable_lines: u32,
    #[serde(default = "default_max_reviewable_files")]
    pub max_reviewable_files: u32,
    #[serde(default)]
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub trusted_authors: Vec<String>,
    #[serde(default = "default_intake_batch_limit")]
    pub intake_batch_limit: u32,
    #[serde(default = "default_ci_grace_seconds")]
    pub ci_grace_seconds: u64,
    #[serde(default = "default_main_ci_watch_seconds")]
    pub main_ci_watch_seconds: u64,
    #[serde(default)]
    pub auto_merge: bool,
    #[serde(default)]
    pub spec_approval: bool,
    #[serde(default, deserialize_with = "post_merge_watch_or_off")]
    pub post_merge_watch: PostMergeWatch,
}

impl Default for FactoryLimits {
    fn default() -> Self {
        Self {
            max_concurrent_builds: default_max_concurrent_builds(),
            max_open_prs: default_max_open_prs(),
            daily_budget_usd: None,
            item_budget_usd: None,
            consecutive_failure_limit: default_consecutive_failure_limit(),
            max_reviewable_lines: default_max_reviewable_lines(),
            max_reviewable_files: default_max_reviewable_files(),
            protected_paths: Vec::new(),
            trusted_authors: Vec::new(),
            intake_batch_limit: default_intake_batch_limit(),
            ci_grace_seconds: default_ci_grace_seconds(),
            main_ci_watch_seconds: default_main_ci_watch_seconds(),
            auto_merge: false,
            spec_approval: false,
            post_merge_watch: PostMergeWatch::default(),
        }
    }
}

impl FactoryLimits {
    pub fn has_valid_daily_budget(&self) -> bool {
        self.daily_budget_usd
            .is_some_and(|budget| budget.is_finite() && budget > 0.0)
    }

    pub fn is_daily_budget_exceeded(&self, spend_today_usd: f64) -> bool {
        let Some(budget) = self.daily_budget_usd else {
            return true;
        };
        if !budget.is_finite() || budget <= 0.0 || !spend_today_usd.is_finite() {
            return true;
        }
        spend_today_usd >= budget
    }

    pub fn is_item_budget_exceeded(&self, item_spend_usd: f64) -> bool {
        let Some(limit) = self.item_budget_usd else {
            return false;
        };
        if !limit.is_finite() || limit <= 0.0 || !item_spend_usd.is_finite() {
            return true;
        }
        item_spend_usd >= limit
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitValidationError {
    AutoMergeUnavailable,
    DailyBudgetRequired,
    InvalidItemBudget,
}

impl LimitValidationError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::AutoMergeUnavailable => "auto_merge_unavailable",
            Self::DailyBudgetRequired => "daily_budget_required",
            Self::InvalidItemBudget => "invalid_item_budget",
        }
    }
}

impl fmt::Display for LimitValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for LimitValidationError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactoryLimitsInputError {
    InvalidRequest(String),
    AutoMergeUnavailable,
}

impl FactoryLimitsInputError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::AutoMergeUnavailable => "auto_merge_unavailable",
        }
    }
}

impl fmt::Display for FactoryLimitsInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(message) => f.write_str(message),
            Self::AutoMergeUnavailable => f.write_str(AUTO_MERGE_UNAVAILABLE_MESSAGE),
        }
    }
}

impl std::error::Error for FactoryLimitsInputError {}

pub fn filter_known_factory_limit_keys(raw: &Value) -> Value {
    let Some(map) = raw.as_object() else {
        return raw.clone();
    };
    Value::Object(
        map.iter()
            .filter(|(key, value)| {
                KNOWN_FACTORY_LIMIT_KEYS.contains(&key.as_str())
                    && !(key.as_str() == "autoMerge" && value.as_bool() == Some(true))
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

pub fn validate_factory_limits_json(
    raw: &Value,
) -> Result<Option<FactoryLimits>, FactoryLimitsInputError> {
    if raw.is_null() {
        return Ok(None);
    }
    let Some(map) = raw.as_object() else {
        return Err(FactoryLimitsInputError::InvalidRequest(
            "limits must be an object or null".to_string(),
        ));
    };
    for key in map.keys() {
        if !KNOWN_FACTORY_LIMIT_KEYS.contains(&key.as_str()) {
            return Err(FactoryLimitsInputError::InvalidRequest(format!(
                "Unknown factory limit key: {key}"
            )));
        }
    }
    if let Some(watch) = map.get("postMergeWatch") {
        if !watch.is_object() {
            return Err(FactoryLimitsInputError::InvalidRequest(
                "limits.postMergeWatch must be an object".to_string(),
            ));
        }
        serde_json::from_value::<PostMergeWatch>(watch.clone()).map_err(|err| {
            FactoryLimitsInputError::InvalidRequest(format!("Invalid limits.postMergeWatch: {err}"))
        })?;
    }
    let parsed = serde_json::from_value::<FactoryLimits>(raw.clone()).map_err(|err| {
        FactoryLimitsInputError::InvalidRequest(format!("Invalid factory limits: {err}"))
    })?;
    if parsed.auto_merge {
        return Err(FactoryLimitsInputError::AutoMergeUnavailable);
    }
    Ok(Some(parsed))
}

pub fn validate_limits_for_mode(
    mode: AutonomyMode,
    limits: &FactoryLimits,
) -> Result<(), LimitValidationError> {
    if limits.auto_merge {
        return Err(LimitValidationError::AutoMergeUnavailable);
    }
    if mode.is_autonomous_factory() && !limits.has_valid_daily_budget() {
        return Err(LimitValidationError::DailyBudgetRequired);
    }
    if let Some(item_budget) = limits.item_budget_usd
        && (!item_budget.is_finite() || item_budget <= 0.0)
    {
        return Err(LimitValidationError::InvalidItemBudget);
    }
    Ok(())
}

fn default_max_concurrent_builds() -> u32 {
    DEFAULT_MAX_CONCURRENT_BUILDS
}

fn default_max_open_prs() -> u32 {
    DEFAULT_MAX_OPEN_PRS
}

fn default_consecutive_failure_limit() -> u32 {
    DEFAULT_CONSECUTIVE_FAILURE_LIMIT
}

fn default_max_reviewable_lines() -> u32 {
    DEFAULT_MAX_REVIEWABLE_LINES
}

fn default_max_reviewable_files() -> u32 {
    DEFAULT_MAX_REVIEWABLE_FILES
}

fn default_intake_batch_limit() -> u32 {
    DEFAULT_INTAKE_BATCH_LIMIT
}

fn default_ci_grace_seconds() -> u64 {
    DEFAULT_CI_GRACE_SECONDS
}

fn default_main_ci_watch_seconds() -> u64 {
    DEFAULT_MAIN_CI_WATCH_SECONDS
}
