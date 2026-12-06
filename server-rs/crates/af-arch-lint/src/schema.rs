use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

pub const RULES_SCHEMA_VERSION: &str = "af-arch-rules/1";
pub const GRAPH_PROTOCOL_VERSION: &str = "af-arch-graph/1";
pub const CHECK_PROTOCOL_VERSION: &str = "af-arch-check/1";
pub const DISCOVERY_SCHEMA_VERSION: &str = "af-arch-discovery/1";
pub const BASELINE_SCHEMA_VERSION: &str = "af-arch-baseline/1";
pub const BACKTEST_SCHEMA_VERSION: &str = "af-arch-backtest/1";

pub const DEFAULT_BASELINE_FILE: &str = ".agent-flow/arch-baseline.json";
pub const CHECKS_DIR_PREFIX: &str = ".agent-flow/checks/";
pub const DEFAULT_ADAPTER_TIMEOUT_SEC: u64 = 15;
pub const MAX_ADAPTER_TIMEOUT_SEC: u64 = 60;
pub const DEFAULT_MAX_DISMISSAL_RATE: f64 = 0.25;
pub const DEFAULT_MIN_EVAL_SAMPLES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleMode {
    Shadow,
    RatchetDiff,
    Blocking,
}

impl RuleMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "shadow" => Ok(Self::Shadow),
            "ratchet_diff" => Ok(Self::RatchetDiff),
            "blocking" => Ok(Self::Blocking),
            other => Err(format!(
                "invalid rule mode '{other}' (expected shadow, ratchet_diff, or blocking)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shadow => "shadow",
            Self::RatchetDiff => "ratchet_diff",
            Self::Blocking => "blocking",
        }
    }

    pub fn strength(self) -> u8 {
        match self {
            Self::Shadow => 0,
            Self::RatchetDiff => 1,
            Self::Blocking => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    SecretFileHygiene,
    FrozenPath,
    DiffTokenRatchet,
    GraphAdapter,
    CheckAdapter,
    AgyTerms,
}

impl RuleKind {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "secret_file_hygiene" => Ok(Self::SecretFileHygiene),
            "frozen_path" => Ok(Self::FrozenPath),
            "diff_token_ratchet" => Ok(Self::DiffTokenRatchet),
            "graph_adapter" => Ok(Self::GraphAdapter),
            "check_adapter" => Ok(Self::CheckAdapter),
            "agy_terms" => Ok(Self::AgyTerms),
            other => Err(format!(
                "invalid rule kind '{other}' (expected secret_file_hygiene, frozen_path, diff_token_ratchet, graph_adapter, check_adapter, or agy_terms)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SecretFileHygiene => "secret_file_hygiene",
            Self::FrozenPath => "frozen_path",
            Self::DiffTokenRatchet => "diff_token_ratchet",
            Self::GraphAdapter => "graph_adapter",
            Self::CheckAdapter => "check_adapter",
            Self::AgyTerms => "agy_terms",
        }
    }

    pub fn requires_adapter(self) -> bool {
        matches!(self, Self::GraphAdapter | Self::CheckAdapter)
    }

    pub fn requires_fixtures(self) -> bool {
        matches!(
            self,
            Self::GraphAdapter | Self::CheckAdapter | Self::AgyTerms
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphPolicy {
    LayerDeny,
    NoCycles,
    AllowedEntries,
}

impl GraphPolicy {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim() {
            "layer_deny" => Ok(Self::LayerDeny),
            "no_cycles" => Ok(Self::NoCycles),
            "allowed_entries" => Ok(Self::AllowedEntries),
            other => Err(format!(
                "invalid graph_policy '{other}' (expected layer_deny, no_cycles, or allowed_entries)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LayerDeny => "layer_deny",
            Self::NoCycles => "no_cycles",
            Self::AllowedEntries => "allowed_entries",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuleFixtures {
    pub positive: String,
    pub negative: String,
}

impl RuleFixtures {
    pub fn is_empty(&self) -> bool {
        self.positive.trim().is_empty() && self.negative.trim().is_empty()
    }

    pub fn is_complete(&self) -> bool {
        !self.positive.trim().is_empty() && !self.negative.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoConfig {
    pub default_branch: String,
    pub baseline_file: String,
    pub exclude_globs: Vec<String>,
}

impl Default for RepoConfig {
    fn default() -> Self {
        Self {
            default_branch: "main".to_string(),
            baseline_file: DEFAULT_BASELINE_FILE.to_string(),
            exclude_globs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleConfig {
    pub id: String,
    pub kind: RuleKind,
    pub mode: RuleMode,
    pub enabled: bool,
    pub description: String,
    pub scope_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub tokens: Vec<String>,
    pub net_delta: bool,
    pub command: Vec<String>,
    pub timeout_sec: u64,
    pub graph_policy: Option<GraphPolicy>,
    pub from_modules: Vec<String>,
    pub deny_targets: Vec<String>,
    pub allowed_entries: Vec<String>,
    pub transitive: bool,
    pub origin: String,
    pub remove_when: String,
    pub max_dismissal_rate: f64,
    pub min_eval_samples: usize,
    pub fixtures: RuleFixtures,
}

impl RuleConfig {
    pub fn new_base(id: impl Into<String>, kind: RuleKind, mode: RuleMode) -> Self {
        Self {
            id: id.into(),
            kind,
            mode,
            enabled: true,
            description: String::new(),
            scope_globs: Vec::new(),
            exclude_globs: Vec::new(),
            tokens: Vec::new(),
            net_delta: false,
            command: Vec::new(),
            timeout_sec: DEFAULT_ADAPTER_TIMEOUT_SEC,
            graph_policy: None,
            from_modules: Vec::new(),
            deny_targets: Vec::new(),
            allowed_entries: Vec::new(),
            transitive: true,
            origin: "bootstrap".to_string(),
            remove_when: String::new(),
            max_dismissal_rate: DEFAULT_MAX_DISMISSAL_RATE,
            min_eval_samples: DEFAULT_MIN_EVAL_SAMPLES,
            fixtures: RuleFixtures::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchRulesConfig {
    pub schema_version: String,
    pub repo: RepoConfig,
    pub rules: Vec<RuleConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchViolation {
    pub rule_id: String,
    pub mode: RuleMode,
    pub path: String,
    pub line: usize,
    pub fingerprint: String,
    pub message: String,
    pub baselined: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_paths: Vec<String>,
}

impl fmt::Display for ArchViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = if self.baselined {
            "BASELINED"
        } else {
            match self.mode {
                RuleMode::Shadow => "SHADOW",
                RuleMode::RatchetDiff => "RATCHET",
                RuleMode::Blocking => "BLOCKING",
            }
        };
        write!(
            f,
            "[{}:{}] {}:{}: {} ({})",
            prefix, self.rule_id, self.path, self.line, self.message, self.fingerprint
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    pub code: &'static str,
    pub message: String,
}

impl ValidationError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub fn validate_config(config: &ArchRulesConfig) -> Result<(), ValidationError> {
    if config.schema_version != RULES_SCHEMA_VERSION {
        return Err(ValidationError::new(
            "invalid_schema_version",
            format!(
                "schema_version must be '{RULES_SCHEMA_VERSION}' (got '{}')",
                config.schema_version
            ),
        ));
    }

    let mut seen_ids = BTreeSet::new();
    for rule in &config.rules {
        if rule.id.trim().is_empty() {
            return Err(ValidationError::new(
                "invalid_rule_id",
                "rule id must not be empty",
            ));
        }
        if !seen_ids.insert(rule.id.clone()) {
            return Err(ValidationError::new(
                "duplicate_rule_id",
                format!("duplicate rule id '{}'", rule.id),
            ));
        }
        if !(0.0..=1.0).contains(&rule.max_dismissal_rate) {
            return Err(ValidationError::new(
                "invalid_rule_threshold",
                format!("rule '{}' max_dismissal_rate must be in 0.0..=1.0", rule.id),
            ));
        }
        if rule.timeout_sec == 0 || rule.timeout_sec > MAX_ADAPTER_TIMEOUT_SEC {
            return Err(ValidationError::new(
                "invalid_timeout",
                format!(
                    "rule '{}' timeout_sec must be between 1 and {MAX_ADAPTER_TIMEOUT_SEC}",
                    rule.id
                ),
            ));
        }

        let declares_graph_fields = rule.graph_policy.is_some()
            || !rule.from_modules.is_empty()
            || !rule.deny_targets.is_empty()
            || !rule.allowed_entries.is_empty();
        if declares_graph_fields && rule.kind != RuleKind::GraphAdapter {
            return Err(ValidationError::new(
                "unsupported_without_graph_adapter",
                format!(
                    "rule '{}' uses graph policy fields without kind = \"graph_adapter\"",
                    rule.id
                ),
            ));
        }

        match rule.kind {
            RuleKind::GraphAdapter => {
                validate_adapter_command(&rule.id, &rule.command)?;
                if rule.graph_policy.is_none() {
                    return Err(ValidationError::new(
                        "missing_graph_policy",
                        format!("graph_adapter rule '{}' must specify graph_policy", rule.id),
                    ));
                }
                if !rule.fixtures.is_complete() {
                    return Err(ValidationError::new(
                        "invalid_rule_fixture",
                        format!(
                            "graph_adapter rule '{}' requires both fixtures.positive and fixtures.negative",
                            rule.id
                        ),
                    ));
                }
                match rule.graph_policy {
                    Some(GraphPolicy::LayerDeny) => {
                        if rule.from_modules.is_empty() || rule.deny_targets.is_empty() {
                            return Err(ValidationError::new(
                                "invalid_graph_policy",
                                format!(
                                    "layer_deny rule '{}' requires non-empty from_modules and deny_targets",
                                    rule.id
                                ),
                            ));
                        }
                    }
                    Some(GraphPolicy::AllowedEntries) => {
                        if rule.deny_targets.is_empty() || rule.allowed_entries.is_empty() {
                            return Err(ValidationError::new(
                                "invalid_graph_policy",
                                format!(
                                    "allowed_entries rule '{}' requires non-empty deny_targets and allowed_entries",
                                    rule.id
                                ),
                            ));
                        }
                    }
                    Some(GraphPolicy::NoCycles) | None => {}
                }
            }
            RuleKind::CheckAdapter => {
                validate_adapter_command(&rule.id, &rule.command)?;
                if !rule.fixtures.is_complete() {
                    return Err(ValidationError::new(
                        "invalid_rule_fixture",
                        format!(
                            "check_adapter rule '{}' requires both fixtures.positive and fixtures.negative",
                            rule.id
                        ),
                    ));
                }
            }
            RuleKind::AgyTerms => {
                if !rule.command.is_empty() {
                    return Err(ValidationError::new(
                        "unexpected_adapter_command",
                        format!(
                            "agy_terms rule '{}' is built-in Rust and must not set command",
                            rule.id
                        ),
                    ));
                }
                if let Err(err) = crate::agy_terms::AgyCheckMode::from_rule_id(&rule.id) {
                    return Err(ValidationError::new("invalid_rule_id", err));
                }
                if !rule.fixtures.is_complete() {
                    return Err(ValidationError::new(
                        "invalid_rule_fixture",
                        format!(
                            "agy_terms rule '{}' requires both fixtures.positive and fixtures.negative",
                            rule.id
                        ),
                    ));
                }
            }
            RuleKind::DiffTokenRatchet => {
                if rule.tokens.is_empty() {
                    return Err(ValidationError::new(
                        "invalid_rule_config",
                        format!(
                            "diff_token_ratchet rule '{}' requires non-empty tokens",
                            rule.id
                        ),
                    ));
                }
            }
            RuleKind::FrozenPath => {
                if rule.scope_globs.is_empty() {
                    return Err(ValidationError::new(
                        "invalid_rule_config",
                        format!(
                            "frozen_path rule '{}' requires non-empty scope_globs",
                            rule.id
                        ),
                    ));
                }
            }
            RuleKind::SecretFileHygiene => {}
        }

        if !rule.fixtures.is_empty() && !rule.fixtures.is_complete() {
            return Err(ValidationError::new(
                "invalid_rule_fixture",
                format!(
                    "rule '{}' must specify both fixtures.positive and fixtures.negative",
                    rule.id
                ),
            ));
        }
    }

    Ok(())
}

pub fn validate_adapter_command(rule_id: &str, command: &[String]) -> Result<(), ValidationError> {
    let Some(program) = command.first() else {
        return Err(ValidationError::new(
            "unsupported_without_adapter_command",
            format!("adapter rule '{rule_id}' must specify a non-empty command"),
        ));
    };
    let normalized = program.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains("..")
        || !normalized.starts_with(CHECKS_DIR_PREFIX)
        || normalized.len() <= CHECKS_DIR_PREFIX.len()
    {
        return Err(ValidationError::new(
            "adapter_path_not_contained",
            format!(
                "adapter rule '{rule_id}' executable '{program}' must be a repo-relative path under '{CHECKS_DIR_PREFIX}' without '..'"
            ),
        ));
    }
    Ok(())
}
