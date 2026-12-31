use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_diff_text::glob::{glob_matches, normalize_posix_path};
use serde::{Deserialize, Serialize};

use crate::manifest::{
    DiffIntegrity, ExcludeReason, ItemDisposition, MANIFEST_SCHEMA, ReviewManifest,
};
use crate::policy::GatePolicy;

const DEFAULT_HUMAN_REQUIRED_GLOBS: [&str; 51] = [
    "REVIEW.md",
    "AGENTS.md",
    "CLAUDE.md",
    "tools/lint-diff.sh",
    "tools/check-adr-ci.sh",
    ".agent-flow/**",
    ".github/**",
    "**/.gitattributes",
    "server-rs/crates/af-adr-lint/**",
    "server-rs/crates/af-arch-lint/**",
    "server-rs/crates/af-diff-text/**",
    "server-rs/crates/af-review-gate/**",
    "tools/check-skills-ci.sh",
    "tools/test-skills-ci-smoke.sh",
    "app/apps/server/drizzle/**",
    "server-rs/crates/af-desk-db/migrations/**",
    "**/migrations/**",
    "server-rs/crates/af-desk-db/src/migrate.rs",
    "design/SPEC/CONTRACTS.md",
    "design/model/**",
    "app/packages/contracts/**",
    "**/auth/**",
    "**/auth.*",
    "**/auth_*",
    "**/auth-*",
    "**/security/**",
    "**/signing/**",
    "**/keys/**",
    "**/certs/**",
    "**/trusted_keys*",
    "**/*.entitlements",
    "**/*.pem",
    "**/*.key",
    "**/*.p12",
    "**/*.jks",
    "**/*.keystore",
    "**/*.cer",
    "**/*.crt",
    "**/*.der",
    "**/*.asc",
    "**/*.gpg",
    "deploy/**",
    "skills/skills.lock.json",
    "**/LICENSE*",
    "**/LICENCE*",
    "**/THIRD_PARTY_NOTICES*",
    "**/Dockerfile*",
    "**/Makefile",
    "**/build.rs",
    "server-rs/Cargo.toml",
    "package.json",
];

const DEFAULT_DOCS_ONLY_GLOBS: [&str; 9] = [
    "**/*.md",
    "docs/**/*.txt",
    "**/*.rst",
    "**/*.png",
    "**/*.jpg",
    "**/*.jpeg",
    "**/*.gif",
    "**/*.webp",
    "**/*.ico",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Low,
    Standard,
    HumanRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierPolicy {
    #[serde(default = "default_human_required_globs")]
    pub human_required_globs: Vec<String>,
    #[serde(default = "default_docs_only_globs")]
    pub docs_only_globs: Vec<String>,
}

impl Default for TierPolicy {
    fn default() -> Self {
        Self {
            human_required_globs: default_human_required_globs(),
            docs_only_globs: default_docs_only_globs(),
        }
    }
}

impl TierPolicy {
    pub fn matching_human_required_glob(&self, path: &str) -> Option<&str> {
        let norm = normalize_posix_path(path);
        if norm.is_empty() {
            return None;
        }
        let lower = norm.to_ascii_lowercase();
        self.human_required_globs
            .iter()
            .find(|glob| {
                glob_matches(glob, &norm) || glob_matches(&glob.to_ascii_lowercase(), &lower)
            })
            .map(String::as_str)
    }

    pub fn is_docs_only_path(&self, path: &str) -> bool {
        let norm = normalize_posix_path(path);
        if norm.is_empty() {
            return false;
        }
        if is_excluded_from_docs(&norm) {
            return false;
        }
        let lower = norm.to_ascii_lowercase();
        self.docs_only_globs.iter().any(|glob| {
            glob_matches(glob, &norm) || glob_matches(&glob.to_ascii_lowercase(), &lower)
        })
    }
}

pub fn default_human_required_globs() -> Vec<String> {
    DEFAULT_HUMAN_REQUIRED_GLOBS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub fn default_docs_only_globs() -> Vec<String> {
    DEFAULT_DOCS_ONLY_GLOBS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum TierReason {
    HumanRequiredPath {
        path: String,
        glob: String,
    },
    PolicyPathTouched {
        path: String,
    },
    SecretPathTouched {
        path: String,
    },
    DiffIncomplete {
        integrity: DiffIntegrity,
    },
    IncrementalManifestNotAllowed {
        base_sha: String,
        range_base_sha: String,
    },
    InvalidManifestPath {
        raw_path: String,
    },
    InvalidManifestMetadata {
        reason: String,
    },
    DocsOnly {
        file_count: usize,
    },
    NonDocPaths {
        paths: Vec<String>,
    },
    NoChangedPaths,
    ReviewerEscalated {
        from: RiskTier,
        to: RiskTier,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierOutcome {
    pub tier: RiskTier,
    pub reasons: Vec<TierReason>,
    pub head_sha: String,
    pub policy_sha256: String,
}

pub fn classify_tier(manifest: &ReviewManifest, policy: &GatePolicy) -> TierOutcome {
    let policy_sha256 = policy.canonical_sha256();
    classify_tier_with_policy_sha(manifest, policy, &policy_sha256)
}

pub fn classify_tier_with_policy_sha(
    manifest: &ReviewManifest,
    policy: &GatePolicy,
    policy_sha256: &str,
) -> TierOutcome {
    let policy_sha256 = policy_sha256.to_string();
    let mut human_reasons = Vec::new();

    if manifest.schema != MANIFEST_SCHEMA {
        human_reasons.push(TierReason::InvalidManifestMetadata {
            reason: format!(
                "unsupported manifest schema '{}': expected '{MANIFEST_SCHEMA}'",
                manifest.schema
            ),
        });
    }

    if manifest.policy_sha256.trim().is_empty() {
        human_reasons.push(TierReason::InvalidManifestMetadata {
            reason: "manifest policy_sha256 is empty".to_string(),
        });
    }

    if manifest.base_sha.trim().is_empty()
        || manifest.range_base_sha.trim().is_empty()
        || manifest.range_base_sha != manifest.base_sha
    {
        human_reasons.push(TierReason::IncrementalManifestNotAllowed {
            base_sha: manifest.base_sha.clone(),
            range_base_sha: manifest.range_base_sha.clone(),
        });
    }

    if manifest.integrity != DiffIntegrity::Complete {
        human_reasons.push(TierReason::DiffIncomplete {
            integrity: manifest.integrity,
        });
    }

    let mut policy_paths: BTreeSet<String> = manifest
        .policy_paths_touched
        .iter()
        .map(|p| normalize_posix_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    let mut secret_paths: BTreeSet<String> = BTreeSet::new();
    let mut matched_human_globs: BTreeMap<String, String> = BTreeMap::new();
    let mut invalid_raw_paths: Vec<String> = Vec::new();

    for item in &manifest.items {
        let norm_path = normalize_posix_path(&item.path);
        if norm_path.is_empty() {
            invalid_raw_paths.push(item.path.clone());
        }
        let norm_old = item
            .old_path
            .as_deref()
            .map(normalize_posix_path)
            .filter(|p| !p.is_empty());

        if matches!(
            item.disposition,
            ItemDisposition::Excluded(ExcludeReason::SecretPath)
        ) {
            if !norm_path.is_empty() {
                secret_paths.insert(norm_path.clone());
            } else {
                secret_paths.insert(item.path.clone());
            }
            if let Some(ref old) = norm_old {
                secret_paths.insert(old.clone());
            }
        }

        for candidate in std::iter::once(norm_path.as_str()).chain(norm_old.as_deref()) {
            if candidate.is_empty() {
                continue;
            }
            if policy.is_policy_path(candidate) {
                policy_paths.insert(candidate.to_string());
            }
            if let Some(glob) = policy.tier.matching_human_required_glob(candidate) {
                matched_human_globs
                    .entry(candidate.to_string())
                    .or_insert_with(|| glob.to_string());
            }
        }
    }

    for raw_path in invalid_raw_paths {
        human_reasons.push(TierReason::InvalidManifestPath { raw_path });
    }
    for path in policy_paths {
        human_reasons.push(TierReason::PolicyPathTouched { path });
    }
    for path in secret_paths {
        human_reasons.push(TierReason::SecretPathTouched { path });
    }
    for (path, glob) in matched_human_globs {
        human_reasons.push(TierReason::HumanRequiredPath { path, glob });
    }

    if !human_reasons.is_empty() {
        return TierOutcome {
            tier: RiskTier::HumanRequired,
            reasons: human_reasons,
            head_sha: manifest.head_sha.clone(),
            policy_sha256,
        };
    }

    if manifest.items.is_empty() {
        return TierOutcome {
            tier: RiskTier::Standard,
            reasons: vec![TierReason::NoChangedPaths],
            head_sha: manifest.head_sha.clone(),
            policy_sha256,
        };
    }

    let mut non_doc_paths = BTreeSet::new();
    for item in &manifest.items {
        let norm_path = normalize_posix_path(&item.path);
        if norm_path.is_empty() || !policy.tier.is_docs_only_path(&norm_path) {
            non_doc_paths.insert(if norm_path.is_empty() {
                item.path.clone()
            } else {
                norm_path
            });
        }
        if let Some(old) = item
            .old_path
            .as_deref()
            .map(normalize_posix_path)
            .filter(|p| !p.is_empty())
            && !policy.tier.is_docs_only_path(&old)
        {
            non_doc_paths.insert(old);
        }
    }

    if non_doc_paths.is_empty() {
        TierOutcome {
            tier: RiskTier::Low,
            reasons: vec![TierReason::DocsOnly {
                file_count: manifest.items.len(),
            }],
            head_sha: manifest.head_sha.clone(),
            policy_sha256,
        }
    } else {
        TierOutcome {
            tier: RiskTier::Standard,
            reasons: vec![TierReason::NonDocPaths {
                paths: non_doc_paths.into_iter().collect(),
            }],
            head_sha: manifest.head_sha.clone(),
            policy_sha256,
        }
    }
}

pub fn default_escalation_target_tier() -> RiskTier {
    RiskTier::HumanRequired
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationRequest {
    #[serde(default = "default_escalation_target_tier")]
    pub target_tier: RiskTier,
    #[serde(default)]
    pub reason: String,
}

impl Default for EscalationRequest {
    fn default() -> Self {
        Self {
            target_tier: default_escalation_target_tier(),
            reason: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierGuards {
    pub check_monotonic_escalation: bool,
}

impl Default for TierGuards {
    fn default() -> Self {
        Self {
            check_monotonic_escalation: true,
        }
    }
}

pub fn apply_raise(
    mut base: TierOutcome,
    escalate: Option<&EscalationRequest>,
    guards: &TierGuards,
) -> TierOutcome {
    let Some(req) = escalate else {
        return base;
    };
    if guards.check_monotonic_escalation {
        if req.target_tier > base.tier {
            let from = base.tier;
            base.tier = req.target_tier;
            base.reasons.push(TierReason::ReviewerEscalated {
                from,
                to: req.target_tier,
                reason: req.reason.clone(),
            });
        }
    } else if req.target_tier != base.tier {
        let from = base.tier;
        base.tier = req.target_tier;
        base.reasons.push(TierReason::ReviewerEscalated {
            from,
            to: req.target_tier,
            reason: req.reason.clone(),
        });
    }
    base
}

fn is_excluded_from_docs(norm_path: &str) -> bool {
    let lower_path = norm_path.to_ascii_lowercase();
    let segments: Vec<&str> = lower_path.split('/').collect();

    if segments.iter().any(|seg| seg.starts_with('.')) {
        return true;
    }

    if segments.first().is_some_and(|seg| *seg == "skills") {
        return true;
    }

    if segments.iter().any(|seg| {
        matches!(
            *seg,
            "__tests__" | "test" | "tests" | "spec" | "e2e" | "licenses" | "licences"
        )
    }) {
        return true;
    }

    if lower_path == "design/spec/contracts.md" || lower_path == "design/design.md" {
        return true;
    }

    if segments.len() >= 2
        && ((segments[0] == "docs" && segments[1] == "adr")
            || (segments[0] == "design" && segments[1] == "spec"))
    {
        return true;
    }

    let Some(file_name) = Path::new(&lower_path).file_name().and_then(|n| n.to_str()) else {
        return true;
    };

    is_agent_instruction_filename(file_name)
        || file_name == "skill.md"
        || is_build_txt_filename(&segments, file_name)
        || is_test_filename(file_name)
        || is_license_or_notice_filename(file_name)
}

fn is_agent_instruction_filename(file_name_lower: &str) -> bool {
    if matches!(
        file_name_lower,
        "claude.md" | "agents.md" | "review.md" | "gemini.md"
    ) {
        return true;
    }
    for prefix in ["claude.", "agents.", "gemini."] {
        if file_name_lower.starts_with(prefix) && file_name_lower.ends_with(".md") {
            return true;
        }
    }
    false
}

fn is_build_txt_filename(segments_lower: &[&str], file_name_lower: &str) -> bool {
    if file_name_lower == "cmakelists.txt" {
        return true;
    }
    if !file_name_lower.ends_with(".txt") {
        return false;
    }
    if segments_lower.len() >= 2 && segments_lower[segments_lower.len() - 2] == "requirements" {
        return true;
    }
    for stem in ["requirements", "constraints"] {
        if file_name_lower == format!("{stem}.txt") {
            return true;
        }
        if let Some(rest) = file_name_lower.strip_prefix(stem)
            && (rest.starts_with('-') || rest.starts_with('_') || rest.starts_with('.'))
        {
            return true;
        }
    }
    false
}

fn is_test_filename(file_name_lower: &str) -> bool {
    file_name_lower.contains(".test.")
        || file_name_lower.contains(".spec.")
        || file_name_lower.contains("_test.")
        || (file_name_lower.starts_with("test_") && file_name_lower.ends_with(".py"))
}

fn is_license_or_notice_filename(file_name_lower: &str) -> bool {
    if file_name_lower.starts_with("third_party_notices") {
        return true;
    }
    for stem in ["license", "licence", "unlicense", "copying", "notice"] {
        if file_name_lower == stem {
            return true;
        }
        if let Some(rest) = file_name_lower.strip_prefix(stem)
            && (rest.starts_with('-') || rest.starts_with('_') || rest.starts_with('.'))
        {
            return true;
        }
    }
    false
}
