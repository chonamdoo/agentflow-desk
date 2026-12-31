use af_diff_text::glob::{glob_matches, matches_any_glob, normalize_posix_path};
use serde::{Deserialize, Serialize};

use crate::breaker::BreakerThresholds;
use crate::sha256_hex;
use crate::tier::TierPolicy;

pub const POLICY_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_POLICY_REL_PATH: &str = ".agent-flow/review-gate-policy.json";

const DEFAULT_LOCKFILE_GLOBS: [&str; 5] = [
    "**/pnpm-lock.yaml",
    "**/package-lock.json",
    "**/yarn.lock",
    "**/Cargo.lock",
    "**/go.sum",
];

const DEFAULT_GENERATED_GLOBS: [&str; 11] = [
    "**/dist/**",
    "**/build/**",
    "**/target/**",
    "**/node_modules/**",
    "**/.next/**",
    "**/out/**",
    "**/*.min.js",
    "**/*.map",
    "**/*.gen.ts",
    "**/__snapshots__/**",
    "**/drizzle/meta/*snapshot.json",
];

const DEFAULT_ALWAYS_REVIEWABLE_GLOBS: [&str; 13] = [
    ".agent-flow/**",
    ".github/workflows/**",
    "**/*_test.rs",
    "**/*.test.ts",
    "**/*.test.tsx",
    "**/*.spec.ts",
    "**/*.spec.tsx",
    "**/tests/**/*.rs",
    "**/tests/**/*.ts",
    "**/tests/**/*.tsx",
    "**/tests/**/*.py",
    "**/tests/**/*.kt",
    "**/tests/**/*.swift",
];

const DEFAULT_POLICY_PATHS: [&str; 12] = [
    "REVIEW.md",
    "AGENTS.md",
    "CLAUDE.md",
    "tools/lint-diff.sh",
    "tools/check-adr-ci.sh",
    ".agent-flow/**",
    ".github/workflows/**",
    "**/.gitattributes",
    "server-rs/crates/af-adr-lint/**",
    "server-rs/crates/af-arch-lint/**",
    "server-rs/crates/af-diff-text/**",
    "server-rs/crates/af-review-gate/**",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateMode {
    #[default]
    Shadow,
    Enforce,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatePolicy {
    #[serde(default = "default_policy_schema")]
    pub schema: u32,
    #[serde(default = "default_exclude_globs")]
    pub exclude_globs: Vec<String>,
    #[serde(default = "default_always_reviewable_globs")]
    pub always_reviewable_globs: Vec<String>,
    #[serde(default = "default_policy_paths")]
    pub policy_paths: Vec<String>,
    #[serde(default)]
    pub tier: TierPolicy,
    #[serde(default = "default_trusted_requesters")]
    pub trusted_requesters: Vec<String>,
    #[serde(default)]
    pub breaker: BreakerThresholds,
    #[serde(default)]
    pub breaker_ack: Option<String>,
    #[serde(default)]
    pub mode: GateMode,
}

impl Default for GatePolicy {
    fn default() -> Self {
        Self {
            schema: default_policy_schema(),
            exclude_globs: default_exclude_globs(),
            always_reviewable_globs: default_always_reviewable_globs(),
            policy_paths: default_policy_paths(),
            tier: TierPolicy::default(),
            trusted_requesters: default_trusted_requesters(),
            breaker: BreakerThresholds::default(),
            breaker_ack: None,
            mode: GateMode::Shadow,
        }
    }
}

impl GatePolicy {
    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }

    pub fn is_policy_path(&self, path: &str) -> bool {
        let norm = normalize_posix_path(path);
        if norm.is_empty() {
            return false;
        }
        let lower = norm.to_ascii_lowercase();
        self.policy_paths.iter().any(|glob| {
            glob_matches(glob, &norm) || glob_matches(&glob.to_ascii_lowercase(), &lower)
        })
    }

    pub fn is_always_reviewable(&self, path: &str) -> bool {
        let norm = normalize_posix_path(path);
        matches_any_glob(&self.always_reviewable_globs, &norm) || self.is_policy_path(&norm)
    }

    pub fn matching_exclude_glob(&self, path: &str) -> Option<&str> {
        let norm = normalize_posix_path(path);
        self.exclude_globs
            .iter()
            .find(|glob| glob_matches(glob, &norm))
            .map(String::as_str)
    }
}

pub fn default_policy_schema() -> u32 {
    POLICY_SCHEMA_VERSION
}

pub fn default_exclude_globs() -> Vec<String> {
    DEFAULT_LOCKFILE_GLOBS
        .iter()
        .chain(DEFAULT_GENERATED_GLOBS.iter())
        .map(|s| (*s).to_string())
        .collect()
}

pub fn default_always_reviewable_globs() -> Vec<String> {
    DEFAULT_ALWAYS_REVIEWABLE_GLOBS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub fn default_policy_paths() -> Vec<String> {
    DEFAULT_POLICY_PATHS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub fn default_trusted_requesters() -> Vec<String> {
    Vec::new()
}

pub fn is_lockfile_path(path: &str) -> bool {
    let norm = normalize_posix_path(path);
    DEFAULT_LOCKFILE_GLOBS
        .iter()
        .any(|glob| glob_matches(glob, &norm))
}

pub fn is_builtin_generated_path(path: &str) -> bool {
    let norm = normalize_posix_path(path);
    DEFAULT_GENERATED_GLOBS
        .iter()
        .any(|glob| glob_matches(glob, &norm))
}

pub fn parse_policy_json(raw: &str) -> Result<GatePolicy, String> {
    let policy: GatePolicy =
        serde_json::from_str(raw).map_err(|err| format!("invalid gate policy JSON: {err}"))?;
    if policy.schema != POLICY_SCHEMA_VERSION {
        return Err(format!(
            "unsupported gate policy schema {}: expected {POLICY_SCHEMA_VERSION}",
            policy.schema
        ));
    }
    policy.breaker.validate()?;
    if policy
        .breaker_ack
        .as_deref()
        .is_some_and(|ack| ack.trim().is_empty())
    {
        return Err("breaker_ack must not be blank when present".to_string());
    }
    Ok(policy)
}
