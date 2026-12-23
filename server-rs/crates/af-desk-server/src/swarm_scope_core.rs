use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead as _, Read as _};
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::providers::{ProviderDescriptor, registered_descriptors};

/// Top-level repository directories permanently blocked from swarm slice ownership.
pub static PROTECTED_ROOT_DIRS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    [".git", ".agent-flow"]
        .into_iter()
        .chain(registered_descriptors().flat_map(ProviderDescriptor::settings_dirs))
        .collect()
});

/// Recommended default board-wide frozen paths (monorepo lockfiles, migrations, generated outputs, contracts).
pub const DEFAULT_FROZEN_PATHS: [&str; 9] = [
    "**/Cargo.lock",
    "**/package-lock.json",
    "**/pnpm-lock.yaml",
    "**/yarn.lock",
    "**/bun.lock",
    "**/bun.lockb",
    "design/SPEC/CONTRACTS.md",
    "server-rs/crates/af-desk-db/migrations/**",
    "app/apps/web/src/generated/**",
];

/// Maximum byte length accepted for a declared scope pattern.
pub const MAX_SCOPE_PATTERN_BYTES: usize = 512;

/// Maximum wildcard tokens (`**`, `*`, `?`) accepted in a declared scope pattern.
pub const MAX_SCOPE_PATTERN_WILDCARDS: usize = 16;

/// Default wall-clock timeout for sterile git inspection commands.
pub const DEFAULT_STERILE_GIT_TIMEOUT: Duration = Duration::from_secs(15);

/// Reason a declared slice scope pattern or batch is rejected before admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ScopeRejectReason {
    #[error("scope pattern must not be empty")]
    EmptyPattern,
    #[error("scope pattern contains invalid characters: {pattern}")]
    InvalidPath { pattern: String },
    #[error("scope pattern exceeds complexity limits ({detail}): {pattern}")]
    PatternTooComplex { pattern: String, detail: String },
    #[error("scope pattern escapes repository root: {pattern}")]
    PathEscape { pattern: String },
    #[error("scope pattern is too broad for parallel ownership: {pattern}")]
    WildcardTooBroad { pattern: String },
    #[error("scope pattern touches protected path '{protected}': {pattern}")]
    ProtectedPath { pattern: String, protected: String },
    #[error("scope pattern overlaps frozen path '{frozen}': {pattern}")]
    FrozenPath { pattern: String, frozen: String },
    #[error("scope pattern '{pattern}' overlaps active lease '{lease_id}' ('{lease_pattern}')")]
    OverlapsActiveLease {
        pattern: String,
        lease_id: String,
        lease_pattern: String,
    },
    #[error(
        "slices '{slice_a}' ('{pattern_a}') and '{slice_b}' ('{pattern_b}') have overlapping scopes"
    )]
    OverlapsSiblingSlice {
        slice_a: String,
        pattern_a: String,
        slice_b: String,
        pattern_b: String,
    },
}

/// Error returned by sterile-git worktree inspection helpers.
#[derive(Debug, Error)]
pub enum ScopeGitError {
    #[error("invalid git base_oid: {0}")]
    InvalidBaseOid(String),
    #[error("path '{path}' is not the git worktree root (toplevel: '{toplevel}')")]
    NotWorktreeRoot { path: String, toplevel: String },
    #[error("failed to execute git {subcommand}: {source}")]
    Spawn {
        subcommand: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("git {subcommand} timed out after {timeout_ms}ms")]
    Timeout {
        subcommand: &'static str,
        timeout_ms: u64,
    },
    #[error("git {subcommand} failed (status {status}): {stderr}")]
    CommandFailed {
        subcommand: &'static str,
        status: i32,
        stderr: String,
    },
}

/// Committed and uncommitted dirty paths measured in a worktree relative to `base_oid`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeDirtyPaths {
    pub committed: Vec<String>,
    pub uncommitted: Vec<String>,
    pub all_paths: Vec<String>,
}

impl WorktreeDirtyPaths {
    /// Returns a copy with baseline ignored harness runtime paths (`.agent-flow/runs/**` only) removed from `uncommitted`.
    ///
    /// Baseline entries outside the harness runtime directory are never exempt, so tampering with a pre-existing
    /// ignored protected file (for example `.claude/settings.local.json`) stays visible.
    #[cfg(test)]
    pub fn without_baseline_ignored(&self, baseline_ignored: &[String]) -> Self {
        let baseline_folded: BTreeSet<String> = baseline_ignored
            .iter()
            .filter(|p| !p.is_empty())
            .filter_map(|p| normalize_concrete_path(p).ok())
            .filter(|p| is_harness_runtime_path(p))
            .map(|p| p.to_ascii_lowercase())
            .collect();
        self.without_uncommitted(|p| baseline_folded.contains(&p.to_ascii_lowercase()))
    }

    /// Returns a copy without any uncommitted path under the harness runtime directory (`.agent-flow/runs/**`).
    pub fn without_harness_runtime_paths(&self) -> Self {
        self.without_uncommitted(is_harness_runtime_path)
    }

    fn without_uncommitted(&self, exempt: impl Fn(&str) -> bool) -> Self {
        let uncommitted: Vec<String> = self
            .uncommitted
            .iter()
            .filter(|p| !exempt(p))
            .cloned()
            .collect();
        let mut all_set = BTreeSet::new();
        all_set.extend(self.committed.iter().cloned());
        all_set.extend(uncommitted.iter().cloned());
        Self {
            committed: self.committed.clone(),
            uncommitted,
            all_paths: all_set.into_iter().collect(),
        }
    }
}

/// Repository-relative directory prefix whose ignored runtime files are owned by the `af` harness.
pub const HARNESS_RUNTIME_DIR_PREFIX: &str = ".agent-flow/runs/";

/// Returns true when `path` normalizes to `.agent-flow/runs` or an entry beneath it (case-insensitive).
pub fn is_harness_runtime_path(path: &str) -> bool {
    normalize_concrete_path(path).is_ok_and(|normalized| {
        let folded = normalized.to_ascii_lowercase();
        folded == HARNESS_RUNTIME_DIR_PREFIX.trim_end_matches('/')
            || folded
                .strip_prefix(HARNESS_RUNTIME_DIR_PREFIX)
                .is_some_and(|rest| !rest.is_empty())
    })
}

impl ScopeRejectReason {
    /// Stable snake_case reason code for this rejection.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EmptyPattern => "empty_pattern",
            Self::InvalidPath { .. } => "invalid_path",
            Self::PatternTooComplex { .. } => "pattern_too_complex",
            Self::PathEscape { .. } => "path_escape",
            Self::WildcardTooBroad { .. } => "wildcard_too_broad",
            Self::ProtectedPath { .. } => "protected_path",
            Self::FrozenPath { .. } => "frozen_path",
            Self::OverlapsActiveLease { .. } => "overlaps_active_lease",
            Self::OverlapsSiblingSlice { .. } => "overlaps_sibling_slice",
        }
    }
}

/// Per-slice outcome of the pure `plan_slices` scope pre-check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanSliceScopeVerdict {
    pub slice_id: String,
    pub accepted: bool,
    pub reason_code: Option<&'static str>,
    pub rejection: Option<ScopeRejectReason>,
    pub normalized_owned_paths: Vec<String>,
}

/// Checks each candidate slice independently against protected paths, frozen paths, and active leases, then
/// rejects later candidates that overlap an earlier accepted sibling. Pure: no filesystem, git, or DB access.
pub fn plan_slices_scope_check(
    candidates: &[CandidateSliceScope],
    active_leases: &[ActiveLease],
    frozen_paths: &[String],
    tracked_files: &[String],
) -> Vec<PlanSliceScopeVerdict> {
    let mut verdicts: Vec<PlanSliceScopeVerdict> = Vec::with_capacity(candidates.len());
    let mut accepted_scopes: Vec<CandidateSliceScope> = Vec::new();

    for candidate in candidates {
        let normalized = match validate_candidate_slices(
            std::slice::from_ref(candidate),
            active_leases,
            frozen_paths,
            tracked_files,
        ) {
            Ok(mut ok) => ok.remove(0),
            Err(reason) => {
                verdicts.push(rejected_verdict(&candidate.slice_id, reason));
                continue;
            }
        };
        let sibling_conflict = accepted_scopes.iter().find_map(|earlier| {
            let pair = [earlier.clone(), normalized.clone()];
            validate_candidate_slices(&pair, &[], frozen_paths, tracked_files).err()
        });
        if let Some(reason) = sibling_conflict {
            verdicts.push(rejected_verdict(&candidate.slice_id, reason));
            continue;
        }
        verdicts.push(PlanSliceScopeVerdict {
            slice_id: candidate.slice_id.clone(),
            accepted: true,
            reason_code: None,
            rejection: None,
            normalized_owned_paths: normalized.owned_paths.clone(),
        });
        accepted_scopes.push(normalized);
    }
    verdicts
}

fn rejected_verdict(slice_id: &str, reason: ScopeRejectReason) -> PlanSliceScopeVerdict {
    PlanSliceScopeVerdict {
        slice_id: slice_id.to_string(),
        accepted: false,
        reason_code: Some(reason.code()),
        rejection: Some(reason),
        normalized_owned_paths: Vec::new(),
    }
}

/// Candidate slice scope declaration submitted for pre-admission validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateSliceScope {
    pub slice_id: String,
    pub owned_paths: Vec<String>,
}

/// Active ownership lease held by an approved, running, or unmerged run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveLease {
    pub lease_id: String,
    pub patterns: Vec<String>,
    pub recovered_from_orphan: bool,
}

/// Runtime scope snapshot for an active or unmerged `af` run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveRunScopeSnapshot {
    pub run_id: String,
    pub slice_id: Option<String>,
    pub declared_owned_paths: Option<Vec<String>>,
    pub dirty_paths: Vec<String>,
}

/// Classification of a runtime scope drift finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeDriftKind {
    OutsideOwnedScope,
    ProtectedPathTouched,
    FrozenPathTouched,
}

/// Single runtime drift entry recorded when a run modifies a disallowed path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ScopeDrift {
    pub run_id: String,
    pub slice_id: Option<String>,
    pub path: String,
    pub kind: ScopeDriftKind,
}

/// Pairwise runtime conflict between two distinct active runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeConflict {
    pub run_a: String,
    pub run_b: String,
    pub overlapping_paths: Vec<String>,
    pub declared_overlaps: Vec<(String, String)>,
}

/// Aggregated result of evaluating runtime scope drift, recovered leases, and pairwise conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeOverlapReport {
    pub scope_drifts: Vec<ScopeDrift>,
    pub conflicts: Vec<RuntimeConflict>,
    pub effective_leases: Vec<ActiveLease>,
}

fn collapse_segment_stars(seg: &str) -> String {
    if seg == "**" {
        return "**".to_string();
    }
    let mut out = String::with_capacity(seg.len());
    let mut prev_star = false;
    for ch in seg.chars() {
        if ch == '*' {
            if !prev_star {
                out.push(ch);
            }
            prev_star = true;
        } else {
            prev_star = false;
            out.push(ch);
        }
    }
    out
}

fn count_pattern_wildcards(segments: &[String]) -> usize {
    let mut count = 0usize;
    for seg in segments {
        if seg == "**" {
            count += 1;
        } else {
            count += seg.bytes().filter(|b| matches!(b, b'*' | b'?')).count();
        }
    }
    count
}

/// Normalizes a repository-relative declared scope pattern and rejects escapes, unbounded wildcards, or DoS patterns.
pub fn normalize_scope_pattern(raw: &str) -> Result<String, ScopeRejectReason> {
    if raw.contains('\0') || raw.chars().any(char::is_control) {
        return Err(ScopeRejectReason::InvalidPath {
            pattern: raw.to_string(),
        });
    }
    if raw.trim().is_empty() {
        return Err(ScopeRejectReason::EmptyPattern);
    }
    if raw != raw.trim() {
        return Err(ScopeRejectReason::InvalidPath {
            pattern: raw.to_string(),
        });
    }
    if raw.len() > MAX_SCOPE_PATTERN_BYTES {
        return Err(ScopeRejectReason::PatternTooComplex {
            pattern: raw.chars().take(64).collect(),
            detail: format!("exceeds {MAX_SCOPE_PATTERN_BYTES} bytes"),
        });
    }
    if raw.starts_with('/') || raw.contains('\\') || has_windows_drive_prefix(raw) {
        return Err(ScopeRejectReason::PathEscape {
            pattern: raw.to_string(),
        });
    }

    let trailing_slash = raw.ends_with('/');
    let mut segments: Vec<String> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ScopeRejectReason::PathEscape {
                pattern: raw.to_string(),
            });
        }
        let collapsed = collapse_segment_stars(seg);
        if collapsed == "**" && segments.last().is_some_and(|prev| prev == "**") {
            continue;
        }
        segments.push(collapsed);
    }
    if segments.is_empty() {
        return Err(ScopeRejectReason::WildcardTooBroad {
            pattern: raw.to_string(),
        });
    }
    if trailing_slash && segments.last().is_none_or(|last| last != "**") {
        segments.push("**".to_string());
    }

    if count_pattern_wildcards(&segments) > MAX_SCOPE_PATTERN_WILDCARDS {
        return Err(ScopeRejectReason::PatternTooComplex {
            pattern: segments.join("/"),
            detail: format!("exceeds {MAX_SCOPE_PATTERN_WILDCARDS} wildcards"),
        });
    }

    let normalized = segments.join("/");
    if is_unbounded_wildcard(&segments) {
        return Err(ScopeRejectReason::WildcardTooBroad {
            pattern: normalized,
        });
    }
    Ok(normalized)
}

/// Normalizes a concrete repository-relative file path from git output without stripping whitespace or legal Unix bytes.
pub fn normalize_concrete_path(raw: &str) -> Result<String, ScopeRejectReason> {
    if raw.contains('\0') {
        return Err(ScopeRejectReason::InvalidPath {
            pattern: raw.to_string(),
        });
    }
    if raw.is_empty() {
        return Err(ScopeRejectReason::EmptyPattern);
    }
    if raw.starts_with('/') {
        return Err(ScopeRejectReason::PathEscape {
            pattern: raw.to_string(),
        });
    }
    let mut segments: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ScopeRejectReason::PathEscape {
                pattern: raw.to_string(),
            });
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(ScopeRejectReason::EmptyPattern);
    }
    Ok(segments.join("/"))
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_unbounded_wildcard(segments: &[String]) -> bool {
    segments
        .iter()
        .all(|seg| matches!(seg.as_str(), "**" | "*"))
}

fn has_glob_meta(segment: &str) -> bool {
    segment.contains(['*', '?'])
}

fn literal_prefix_segments(pattern: &str) -> Vec<&str> {
    pattern
        .split('/')
        .filter(|seg| !seg.is_empty())
        .take_while(|seg| !has_glob_meta(seg))
        .collect()
}

fn prefix_segments_eq(a: &[&str], b: &[&str], case_insensitive: bool) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            if case_insensitive {
                x.eq_ignore_ascii_case(y)
            } else {
                x == y
            }
        })
}

fn glob_segment_matches_inner(p: &[u8], n: &[u8], case_insensitive: bool) -> bool {
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ni = 0usize;

    while ni < n.len() {
        if pi < p.len() && p[pi] == b'*' {
            while pi < p.len() && p[pi] == b'*' {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ni = ni;
        } else if pi < p.len()
            && (p[pi] == b'?'
                || if case_insensitive {
                    p[pi].eq_ignore_ascii_case(&n[ni])
                } else {
                    p[pi] == n[ni]
                })
        {
            pi += 1;
            ni += 1;
        } else if let Some(sp) = star_pi {
            star_ni += 1;
            ni = star_ni;
            pi = sp;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn glob_parts_matches(pattern: &[&str], path: &[&str], case_insensitive: bool) -> bool {
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ni = 0usize;

    while ni < path.len() {
        if pi < pattern.len() && pattern[pi] == "**" {
            while pi < pattern.len() && pattern[pi] == "**" {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ni = ni;
        } else if pi < pattern.len()
            && glob_segment_matches_inner(
                pattern[pi].as_bytes(),
                path[ni].as_bytes(),
                case_insensitive,
            )
        {
            pi += 1;
            ni += 1;
        } else if let Some(sp) = star_pi {
            star_ni += 1;
            ni = star_ni;
            pi = sp;
        } else {
            return false;
        }
    }

    while pi < pattern.len() && pattern[pi] == "**" {
        pi += 1;
    }
    pi == pattern.len()
}

fn glob_matches_with_case(pattern: &str, path: &str, case_insensitive: bool) -> bool {
    let expanded = match pattern.strip_suffix('/') {
        Some(dir) => format!("{dir}/**"),
        None => pattern.to_owned(),
    };
    let pat_parts: Vec<&str> = expanded.split('/').filter(|s| !s.is_empty()).collect();
    let path_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pat_parts.is_empty() || path_parts.is_empty() {
        return false;
    }
    glob_parts_matches(&pat_parts, &path_parts, case_insensitive)
}

/// Returns `true` when repository-relative `path` matches glob `pattern` (`*`, `?`, `**`, literal `[`).
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    glob_matches_with_case(pattern, path, false)
}

/// Returns the first protected root touched by a pattern or concrete path, if any.
pub fn find_protected_root_hit(pattern_or_path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = pattern_or_path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let first = *parts.first()?;

    for &protected in PROTECTED_ROOT_DIRS.iter() {
        if parts.iter().any(|seg| seg.eq_ignore_ascii_case(protected)) {
            return Some(protected);
        }
        if first != "**" && glob_segment_matches_inner(first.as_bytes(), protected.as_bytes(), true)
        {
            return Some(protected);
        }
        if parts.iter().any(|seg| {
            *seg != "**"
                && *seg != "*"
                && glob_segment_matches_inner(seg.as_bytes(), protected.as_bytes(), true)
        }) {
            return Some(protected);
        }
    }
    if first == "**" {
        return Some(PROTECTED_ROOT_DIRS[0]);
    }
    None
}

fn overlaps_normalized_with_case(
    a: &str,
    b: &str,
    tracked_files: &[String],
    case_insensitive: bool,
) -> bool {
    let pa = literal_prefix_segments(a);
    let pb = literal_prefix_segments(b);
    let n = pa.len().min(pb.len());
    prefix_segments_eq(&pa[..n], &pb[..n], case_insensitive)
        || tracked_files.iter().any(|file| {
            let concrete = normalize_concrete_path(file).unwrap_or_else(|_| file.clone());
            glob_matches_with_case(a, &concrete, case_insensitive)
                && glob_matches_with_case(b, &concrete, case_insensitive)
        })
}

/// Checks conservative overlap matching `agentFlow/crates/af-cli/src/plan.rs:383-390` (fail-closed on invalid patterns).
pub fn overlaps_on_tracked_tree(a: &str, b: &str, tracked_files: &[String]) -> bool {
    let Ok(na) = normalize_scope_pattern(a) else {
        return true;
    };
    let Ok(nb) = normalize_scope_pattern(b) else {
        return true;
    };
    overlaps_normalized_with_case(&na, &nb, tracked_files, false)
}

/// Expands `**/` frozen templates against `tracked_files` into concrete paths suitable for `af` plans.
pub fn resolve_frozen_paths_for_tree(
    frozen_templates: &[String],
    tracked_files: &[String],
) -> Vec<String> {
    let mut out = BTreeSet::new();
    for raw in frozen_templates {
        let Ok(norm) = normalize_scope_pattern(raw) else {
            if !raw.is_empty() {
                out.insert(raw.clone());
            }
            continue;
        };
        if norm.starts_with("**/") {
            for file in tracked_files {
                let concrete = normalize_concrete_path(file).unwrap_or_else(|_| file.clone());
                if glob_matches_with_case(&norm, &concrete, true) {
                    out.insert(concrete);
                }
            }
        } else {
            out.insert(norm);
        }
    }
    out.into_iter().collect()
}

fn scope_overlaps_frozen_template(
    normalized_scope: &str,
    frozen_raw: &str,
    tracked_files: &[String],
) -> bool {
    let Ok(norm_frozen) = normalize_scope_pattern(frozen_raw) else {
        return match normalize_concrete_path(frozen_raw) {
            Ok(concrete) => {
                glob_matches_with_case(normalized_scope, &concrete, true)
                    || concrete.eq_ignore_ascii_case(normalized_scope)
                    || overlaps_normalized_with_case(
                        normalized_scope,
                        &concrete,
                        tracked_files,
                        true,
                    )
            }
            Err(_) => true,
        };
    };

    if let Some(tail) = norm_frozen.strip_prefix("**/")
        && !tail.contains('/')
    {
        if tracked_files.iter().any(|file| {
            let concrete = normalize_concrete_path(file).unwrap_or_else(|_| file.clone());
            glob_matches_with_case(normalized_scope, &concrete, true)
                && glob_matches_with_case(&norm_frozen, &concrete, true)
        }) {
            return true;
        }
        if glob_matches_with_case(&norm_frozen, normalized_scope, true)
            || glob_matches_with_case(normalized_scope, tail, true)
        {
            return true;
        }
        if let Some(last_seg) = normalized_scope.rsplit('/').next()
            && last_seg != "**"
            && last_seg != "*"
            && glob_segment_matches_inner(last_seg.as_bytes(), tail.as_bytes(), true)
        {
            return true;
        }
        return false;
    }

    overlaps_normalized_with_case(normalized_scope, &norm_frozen, tracked_files, true)
}

fn scope_overlaps_lease_entry(
    normalized_scope: &str,
    lease_entry: &str,
    recovered_from_orphan: bool,
    tracked_files: &[String],
) -> bool {
    if recovered_from_orphan {
        let concrete =
            normalize_concrete_path(lease_entry).unwrap_or_else(|_| lease_entry.to_string());
        if concrete.is_empty() {
            return true;
        }
        if glob_matches_with_case(normalized_scope, &concrete, true)
            || concrete.eq_ignore_ascii_case(normalized_scope)
        {
            return true;
        }
        let pa = literal_prefix_segments(normalized_scope);
        let pb: Vec<&str> = concrete.split('/').filter(|s| !s.is_empty()).collect();
        let n = pa.len().min(pb.len());
        return prefix_segments_eq(&pa[..n], &pb[..n], true);
    }

    match normalize_scope_pattern(lease_entry) {
        Ok(norm_lease) => {
            overlaps_normalized_with_case(normalized_scope, &norm_lease, tracked_files, true)
        }
        Err(_) => true,
    }
}

/// Validates a single declared slice pattern against normalization, protected paths, and `frozen[]`.
pub fn validate_scope_pattern(
    raw_pattern: &str,
    frozen_paths: &[String],
    tracked_files: &[String],
) -> Result<String, ScopeRejectReason> {
    let normalized = normalize_scope_pattern(raw_pattern)?;
    if let Some(protected) = find_protected_root_hit(&normalized) {
        return Err(ScopeRejectReason::ProtectedPath {
            pattern: normalized,
            protected: protected.to_string(),
        });
    }
    if let Some(protected) = tracked_files.iter().find_map(|file| {
        let concrete = normalize_concrete_path(file).unwrap_or_else(|_| file.clone());
        if glob_matches_with_case(&normalized, &concrete, true) {
            find_protected_root_hit(&concrete)
        } else {
            None
        }
    }) {
        return Err(ScopeRejectReason::ProtectedPath {
            pattern: normalized,
            protected: protected.to_string(),
        });
    }

    for frozen in frozen_paths {
        if scope_overlaps_frozen_template(&normalized, frozen, tracked_files) {
            return Err(ScopeRejectReason::FrozenPath {
                pattern: normalized,
                frozen: frozen.clone(),
            });
        }
    }
    Ok(normalized)
}

/// Validates a batch of candidate slices against protected paths, `frozen[]`, active leases, and each other.
pub fn validate_candidate_slices(
    candidates: &[CandidateSliceScope],
    active_leases: &[ActiveLease],
    frozen_paths: &[String],
    tracked_files: &[String],
) -> Result<Vec<CandidateSliceScope>, ScopeRejectReason> {
    let mut normalized_slices: Vec<CandidateSliceScope> = Vec::with_capacity(candidates.len());

    for candidate in candidates {
        if candidate.owned_paths.is_empty() {
            return Err(ScopeRejectReason::EmptyPattern);
        }
        let mut normalized_paths = Vec::with_capacity(candidate.owned_paths.len());
        for raw in &candidate.owned_paths {
            let norm = validate_scope_pattern(raw, frozen_paths, tracked_files)?;
            for lease in active_leases {
                for lease_pat in &lease.patterns {
                    if scope_overlaps_lease_entry(
                        &norm,
                        lease_pat,
                        lease.recovered_from_orphan,
                        tracked_files,
                    ) {
                        return Err(ScopeRejectReason::OverlapsActiveLease {
                            pattern: norm,
                            lease_id: lease.lease_id.clone(),
                            lease_pattern: lease_pat.clone(),
                        });
                    }
                }
            }
            normalized_paths.push(norm);
        }
        normalized_slices.push(CandidateSliceScope {
            slice_id: candidate.slice_id.clone(),
            owned_paths: normalized_paths,
        });
    }

    for i in 0..normalized_slices.len() {
        for j in (i + 1)..normalized_slices.len() {
            for pat_a in &normalized_slices[i].owned_paths {
                for pat_b in &normalized_slices[j].owned_paths {
                    if overlaps_normalized_with_case(pat_a, pat_b, tracked_files, true) {
                        return Err(ScopeRejectReason::OverlapsSiblingSlice {
                            slice_a: normalized_slices[i].slice_id.clone(),
                            pattern_a: pat_a.clone(),
                            slice_b: normalized_slices[j].slice_id.clone(),
                            pattern_b: pat_b.clone(),
                        });
                    }
                }
            }
        }
    }

    Ok(normalized_slices)
}

fn validate_base_oid(base_oid: &str) -> Result<&str, ScopeGitError> {
    let trimmed = base_oid.trim();
    if !(4..=64).contains(&trimmed.len()) || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ScopeGitError::InvalidBaseOid(base_oid.to_string()));
    }
    Ok(trimmed)
}

fn run_sterile_git_with_timeout(
    worktree: &Path,
    subcommand: &'static str,
    args: &[&str],
    timeout: Duration,
) -> Result<Vec<u8>, ScopeGitError> {
    let mut cmd = crate::git_env::git_std_command();
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .arg("-C")
        .arg(worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            subcommand,
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|source| ScopeGitError::Spawn { subcommand, source })?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let stdout_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(ScopeGitError::Timeout {
                        subcommand,
                        timeout_ms: timeout.as_millis() as u64,
                    });
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(ScopeGitError::Spawn { subcommand, source });
            }
        }
    };

    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        return Err(ScopeGitError::CommandFailed {
            subcommand,
            status: status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&stderr).trim().to_string(),
        });
    }
    Ok(stdout)
}

fn verify_worktree_root(worktree: &Path, timeout: Duration) -> Result<(), ScopeGitError> {
    let stdout =
        run_sterile_git_with_timeout(worktree, "rev-parse", &["--show-toplevel"], timeout)?;
    let toplevel_raw = String::from_utf8_lossy(&stdout);
    let toplevel_str = toplevel_raw.trim_end_matches(['\r', '\n']);
    let canon_worktree = fs::canonicalize(worktree).unwrap_or_else(|_| worktree.to_path_buf());
    let canon_toplevel = fs::canonicalize(Path::new(toplevel_str))
        .unwrap_or_else(|_| Path::new(toplevel_str).to_path_buf());
    if canon_worktree != canon_toplevel {
        return Err(ScopeGitError::NotWorktreeRoot {
            path: canon_worktree.display().to_string(),
            toplevel: canon_toplevel.display().to_string(),
        });
    }
    Ok(())
}

fn parse_nul_path_list(bytes: &[u8]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in bytes.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let raw = String::from_utf8_lossy(entry);
        let normalized = normalize_concrete_path(&raw).unwrap_or_else(|_| raw.into_owned());
        if !normalized.is_empty() {
            out.insert(normalized);
        }
    }
    out
}

pub(crate) struct PorcelainV1ZEntry {
    pub index: char,
    pub working_tree: char,
    pub path: String,
    pub orig_path: Option<String>,
}

pub(crate) struct PorcelainV1ZParsed {
    pub branch_header: Option<String>,
    pub entries: Vec<PorcelainV1ZEntry>,
}

pub(crate) fn parse_porcelain_v1_z_entries(bytes: &[u8]) -> PorcelainV1ZParsed {
    let tokens: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut branch_header: Option<String> = None;
    let mut entries = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        i += 1;
        if let Some(rest) = tok.strip_prefix(b"## ") {
            if branch_header.is_none() {
                branch_header = Some(String::from_utf8_lossy(rest).into_owned());
            }
            continue;
        }
        if tok.len() < 4 || tok[2] != b' ' {
            continue;
        }
        let x = tok[0];
        let y = tok[1];
        let path = String::from_utf8_lossy(&tok[3..]).into_owned();
        let orig_path =
            if (matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C')) && i < tokens.len() {
                let orig_tok = tokens[i];
                i += 1;
                (!orig_tok.is_empty()).then(|| String::from_utf8_lossy(orig_tok).into_owned())
            } else {
                None
            };
        entries.push(PorcelainV1ZEntry {
            index: x as char,
            working_tree: y as char,
            path,
            orig_path,
        });
    }
    PorcelainV1ZParsed {
        branch_header,
        entries,
    }
}

fn parse_porcelain_v1_z(bytes: &[u8]) -> BTreeSet<String> {
    let parsed = parse_porcelain_v1_z_entries(bytes);
    let mut out = BTreeSet::new();
    for entry in parsed.entries {
        let path = normalize_concrete_path(&entry.path).unwrap_or(entry.path);
        if !path.is_empty() {
            out.insert(path);
        }
        if let Some(orig_raw) = entry.orig_path {
            let orig = normalize_concrete_path(&orig_raw).unwrap_or(orig_raw);
            if !orig.is_empty() {
                out.insert(orig);
            }
        }
    }
    out
}

fn protected_non_git_pathspecs() -> Vec<String> {
    let mut specs = Vec::new();
    for &dir in PROTECTED_ROOT_DIRS.iter() {
        if dir == ".git" {
            continue;
        }
        specs.push(format!(":(icase){dir}"));
        specs.push(format!(":(icase,glob)**/{dir}"));
        specs.push(format!(":(icase,glob)**/{dir}/**"));
    }
    specs
}

/// Lists tracked repository paths at `base_oid` using sterile git with `--full-tree` and bounded timeout.
pub fn list_tracked_files_at_oid_with_timeout(
    repo: &Path,
    base_oid: &str,
    timeout: Duration,
) -> Result<Vec<String>, ScopeGitError> {
    let oid = validate_base_oid(base_oid)?;
    let stdout = run_sterile_git_with_timeout(
        repo,
        "ls-tree",
        &["-r", "--full-tree", "--name-only", "-z", oid],
        timeout,
    )?;
    Ok(parse_nul_path_list(&stdout).into_iter().collect())
}

/// Lists tracked repository paths at `base_oid` using sterile git (`DEFAULT_STERILE_GIT_TIMEOUT`).
pub fn list_tracked_files_at_oid(
    repo: &Path,
    base_oid: &str,
) -> Result<Vec<String>, ScopeGitError> {
    list_tracked_files_at_oid_with_timeout(repo, base_oid, DEFAULT_STERILE_GIT_TIMEOUT)
}

/// Measures committed, uncommitted, and gitignored protected-dir paths via sterile git with bounded timeout.
///
/// The protected-directory ignored scan includes all gitignored paths under protected roots at any depth
/// (case-insensitively), including runtime files that `af` may create under `.agent-flow/runs/**`.
/// Callers with pre-existing baseline ignored files can subtract them via `WorktreeDirtyPaths::without_baseline_ignored`.
pub fn detect_worktree_dirty_paths_with_timeout(
    worktree: &Path,
    base_oid: &str,
    timeout: Duration,
) -> Result<WorktreeDirtyPaths, ScopeGitError> {
    let oid = validate_base_oid(base_oid)?;
    verify_worktree_root(worktree, timeout)?;

    let rev_range = format!("{oid}..HEAD");
    let diff_stdout = run_sterile_git_with_timeout(
        worktree,
        "diff",
        &["--name-only", "--no-renames", "-z", &rev_range],
        timeout,
    )?;
    let status_stdout = run_sterile_git_with_timeout(
        worktree,
        "status",
        &["--porcelain=v1", "-z", "-uall"],
        timeout,
    )?;

    let protected_specs = protected_non_git_pathspecs();
    let mut ignored_args: Vec<&str> =
        vec!["--porcelain=v1", "-z", "--ignored=matching", "-uall", "--"];
    ignored_args.extend(protected_specs.iter().map(String::as_str));
    let ignored_stdout = run_sterile_git_with_timeout(worktree, "status", &ignored_args, timeout)?;

    let committed_set = parse_nul_path_list(&diff_stdout);
    let mut uncommitted_set = parse_porcelain_v1_z(&status_stdout);
    uncommitted_set.extend(parse_porcelain_v1_z(&ignored_stdout));

    let mut all_set = BTreeSet::new();
    all_set.extend(committed_set.iter().cloned());
    all_set.extend(uncommitted_set.iter().cloned());

    Ok(WorktreeDirtyPaths {
        committed: committed_set.into_iter().collect(),
        uncommitted: uncommitted_set.into_iter().collect(),
        all_paths: all_set.into_iter().collect(),
    })
}

/// Measures committed and uncommitted (including gitignored protected-dir) paths via sterile git.
#[cfg(test)]
pub fn detect_worktree_dirty_paths(
    worktree: &Path,
    base_oid: &str,
) -> Result<WorktreeDirtyPaths, ScopeGitError> {
    detect_worktree_dirty_paths_with_timeout(worktree, base_oid, DEFAULT_STERILE_GIT_TIMEOUT)
}

/// Resolves the full `HEAD` commit oid of `repo` via sterile git.
pub fn resolve_head_oid_with_timeout(
    repo: &Path,
    timeout: Duration,
) -> Result<String, ScopeGitError> {
    let stdout = run_sterile_git_with_timeout(repo, "rev-parse", &["--verify", "HEAD"], timeout)?;
    let oid = String::from_utf8_lossy(&stdout).trim().to_string();
    validate_base_oid(&oid)?;
    Ok(oid)
}

/// Resolves the merge-base between the worktree `HEAD` and `reference_oid` (the fork point used as scope baseline).
pub fn resolve_fork_point_with_timeout(
    worktree: &Path,
    reference_oid: &str,
    timeout: Duration,
) -> Result<String, ScopeGitError> {
    let reference = validate_base_oid(reference_oid)?;
    let stdout =
        run_sterile_git_with_timeout(worktree, "merge-base", &["HEAD", reference], timeout)?;
    let oid = String::from_utf8_lossy(&stdout).trim().to_string();
    validate_base_oid(&oid)?;
    Ok(oid)
}

fn optional_git_lines(
    worktree: &Path,
    subcommand: &'static str,
    args: &[&str],
    timeout: Duration,
) -> Result<Vec<String>, ScopeGitError> {
    match run_sterile_git_with_timeout(worktree, subcommand, args, timeout) {
        Ok(stdout) => Ok(String::from_utf8_lossy(&stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect()),
        Err(ScopeGitError::CommandFailed { .. }) => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

fn created_oid_of_first_log_line(line: &str) -> Option<String> {
    let mut fields = line.split(' ');
    let previous = fields.next()?;
    let created = fields.next().filter(|oid| validate_base_oid(oid).is_ok())?;
    (previous.len() == created.len() && previous.bytes().all(|byte| byte == b'0'))
        .then(|| created.to_string())
}

fn run_branch_created_at(
    worktree: &Path,
    run_id: &str,
    timeout: Duration,
) -> Result<Option<String>, ScopeGitError> {
    let log_name = format!("logs/refs/heads/int-{run_id}");
    let Some(log) =
        optional_git_lines(worktree, "rev-parse", &["--git-path", &log_name], timeout)?.pop()
    else {
        return Ok(None);
    };
    let first = fs::File::open(worktree.join(log))
        .ok()
        .and_then(|file| std::io::BufReader::new(file).lines().next())
        .and_then(Result::ok);
    Ok(first.as_deref().and_then(created_oid_of_first_log_line))
}

pub fn resolve_origin_default_oid_with_timeout(
    repo: &Path,
    timeout: Duration,
) -> Result<Option<String>, ScopeGitError> {
    Ok(optional_git_lines(
        repo,
        "rev-parse",
        &["--verify", "--quiet", "refs/remotes/origin/HEAD^{commit}"],
        timeout,
    )?
    .pop())
}

pub fn resolve_run_fork_points_with_timeout(
    worktree: &Path,
    run_id: &str,
    project_head: &str,
    merged_from: Option<&str>,
    timeout: Duration,
) -> Result<Vec<String>, ScopeGitError> {
    let created_at = run_branch_created_at(worktree, run_id, timeout)?;
    let mut forks = BTreeSet::new();
    for reference in [created_at.as_deref(), Some(project_head), merged_from]
        .into_iter()
        .flatten()
    {
        let oid = validate_base_oid(reference)?;
        forks.extend(optional_git_lines(
            worktree,
            "merge-base",
            &["HEAD", oid],
            timeout,
        )?);
    }
    if forks.is_empty() {
        return resolve_fork_point_with_timeout(worktree, project_head, timeout)
            .map(|fork| vec![fork]);
    }
    let mut args = vec!["--independent"];
    args.extend(forks.iter().map(String::as_str));
    let stdout = run_sterile_git_with_timeout(worktree, "merge-base", &args, timeout)?;
    Ok(String::from_utf8_lossy(&stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect())
}

fn path_matches_frozen_runtime(path: &str, frozen_raw: &str) -> bool {
    match normalize_scope_pattern(frozen_raw) {
        Ok(norm_frozen) => glob_matches_with_case(&norm_frozen, path, true),
        Err(_) => match normalize_concrete_path(frozen_raw) {
            Ok(concrete) => concrete.eq_ignore_ascii_case(path),
            Err(_) => true,
        },
    }
}

/// Evaluates runtime scope drifts, orphan-run lease recovery, and pairwise active-run conflicts.
pub fn evaluate_runtime_overlaps(
    runs: &[ActiveRunScopeSnapshot],
    frozen_paths: &[String],
    tracked_files: &[String],
) -> RuntimeOverlapReport {
    let mut drift_set: BTreeSet<ScopeDrift> = BTreeSet::new();
    let mut effective_leases: Vec<ActiveLease> = Vec::with_capacity(runs.len());
    let mut per_run_dirty: Vec<BTreeSet<String>> = Vec::with_capacity(runs.len());
    let mut per_run_dirty_folded: Vec<BTreeMap<String, String>> = Vec::with_capacity(runs.len());
    let mut per_run_declared: Vec<Option<Vec<String>>> = Vec::with_capacity(runs.len());

    for run in runs {
        let mut dirty = BTreeSet::new();
        let mut dirty_folded = BTreeMap::new();
        for raw_path in &run.dirty_paths {
            if raw_path.is_empty() {
                continue;
            }
            let normalized = normalize_concrete_path(raw_path).unwrap_or_else(|_| raw_path.clone());
            dirty_folded
                .entry(normalized.to_ascii_lowercase())
                .or_insert_with(|| normalized.clone());
            dirty.insert(normalized);
        }

        let declared: Option<Vec<String>> = run.declared_owned_paths.as_ref().map(|paths| {
            paths
                .iter()
                .filter_map(|p| normalize_scope_pattern(p).ok())
                .collect()
        });

        for path in &dirty {
            if find_protected_root_hit(path).is_some() {
                drift_set.insert(ScopeDrift {
                    run_id: run.run_id.clone(),
                    slice_id: run.slice_id.clone(),
                    path: path.clone(),
                    kind: ScopeDriftKind::ProtectedPathTouched,
                });
            }
            if frozen_paths
                .iter()
                .any(|f| path_matches_frozen_runtime(path, f))
            {
                drift_set.insert(ScopeDrift {
                    run_id: run.run_id.clone(),
                    slice_id: run.slice_id.clone(),
                    path: path.clone(),
                    kind: ScopeDriftKind::FrozenPathTouched,
                });
            }
            if let Some(ref owned) = declared
                && !owned
                    .iter()
                    .any(|pat| glob_matches_with_case(pat, path, true))
            {
                drift_set.insert(ScopeDrift {
                    run_id: run.run_id.clone(),
                    slice_id: run.slice_id.clone(),
                    path: path.clone(),
                    kind: ScopeDriftKind::OutsideOwnedScope,
                });
            }
        }

        let mut lease_patterns = BTreeSet::new();
        let recovered_from_orphan = declared.is_none();
        if let Some(ref owned) = declared {
            lease_patterns.extend(owned.iter().cloned());
        }
        lease_patterns.extend(dirty.iter().cloned());
        effective_leases.push(ActiveLease {
            lease_id: run.slice_id.clone().unwrap_or_else(|| run.run_id.clone()),
            patterns: lease_patterns.into_iter().collect(),
            recovered_from_orphan,
        });

        per_run_dirty.push(dirty);
        per_run_dirty_folded.push(dirty_folded);
        per_run_declared.push(declared);
    }

    let mut path_conflict_map: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut decl_conflict_map: BTreeMap<(String, String), BTreeSet<(String, String)>> =
        BTreeMap::new();

    for i in 0..runs.len() {
        for j in (i + 1)..runs.len() {
            if runs[i].run_id == runs[j].run_id {
                continue;
            }
            let mut path_overlaps = BTreeSet::new();
            let mut decl_overlaps = BTreeSet::new();

            for p in &per_run_dirty[i] {
                let folded = p.to_ascii_lowercase();
                if per_run_dirty_folded[j].contains_key(&folded) {
                    path_overlaps.insert(p.clone());
                }
                if let Some(ref decl_j) = per_run_declared[j]
                    && decl_j
                        .iter()
                        .any(|pat| glob_matches_with_case(pat, p, true))
                {
                    path_overlaps.insert(p.clone());
                }
            }
            for p in &per_run_dirty[j] {
                if let Some(ref decl_i) = per_run_declared[i]
                    && decl_i
                        .iter()
                        .any(|pat| glob_matches_with_case(pat, p, true))
                {
                    path_overlaps.insert(p.clone());
                }
            }
            if let (Some(decl_i), Some(decl_j)) = (&per_run_declared[i], &per_run_declared[j]) {
                for pat_a in decl_i {
                    for pat_b in decl_j {
                        if overlaps_normalized_with_case(pat_a, pat_b, tracked_files, true) {
                            let ordered = if runs[i].run_id <= runs[j].run_id {
                                (pat_a.clone(), pat_b.clone())
                            } else {
                                (pat_b.clone(), pat_a.clone())
                            };
                            decl_overlaps.insert(ordered);
                        }
                    }
                }
            }

            if !path_overlaps.is_empty() || !decl_overlaps.is_empty() {
                let pair = if runs[i].run_id <= runs[j].run_id {
                    (runs[i].run_id.clone(), runs[j].run_id.clone())
                } else {
                    (runs[j].run_id.clone(), runs[i].run_id.clone())
                };
                if !path_overlaps.is_empty() {
                    path_conflict_map
                        .entry(pair.clone())
                        .or_default()
                        .extend(path_overlaps);
                }
                if !decl_overlaps.is_empty() {
                    decl_conflict_map
                        .entry(pair)
                        .or_default()
                        .extend(decl_overlaps);
                }
            }
        }
    }

    let mut all_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    all_pairs.extend(path_conflict_map.keys().cloned());
    all_pairs.extend(decl_conflict_map.keys().cloned());

    let conflicts = all_pairs
        .into_iter()
        .map(|pair| {
            let overlapping_paths = path_conflict_map
                .remove(&pair)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default();
            let declared_overlaps = decl_conflict_map
                .remove(&pair)
                .map(|s| s.into_iter().collect())
                .unwrap_or_default();
            RuntimeConflict {
                run_a: pair.0,
                run_b: pair.1,
                overlapping_paths,
                declared_overlaps,
            }
        })
        .collect();

    RuntimeOverlapReport {
        scope_drifts: drift_set.into_iter().collect(),
        conflicts,
        effective_leases,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    struct TempGitRepo {
        root: PathBuf,
        main_dir: PathBuf,
        base_oid: String,
    }

    impl TempGitRepo {
        fn init(prefix: &str) -> Self {
            let root = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
            let main_dir = root.join("main");
            fs::create_dir_all(main_dir.join("crates/a/src")).expect("create crates/a/src");
            fs::create_dir_all(main_dir.join("crates/b/src")).expect("create crates/b/src");
            fs::write(
                main_dir.join("crates/a/src/lib.rs"),
                "pub fn a() -> i32 { 1 }\n",
            )
            .expect("write a/lib.rs");
            fs::write(
                main_dir.join("crates/b/src/lib.rs"),
                "pub fn b() -> i32 { 2 }\n",
            )
            .expect("write b/lib.rs");
            fs::write(main_dir.join("Cargo.lock"), "# lock\n").expect("write Cargo.lock");

            run_git(&main_dir, &["init", "-b", "main"]);
            run_git(&main_dir, &["config", "user.name", "Test"]);
            run_git(&main_dir, &["config", "user.email", "test@example.com"]);
            run_git(&main_dir, &["add", "."]);
            run_git(&main_dir, &["commit", "-m", "init"]);
            let base_oid = run_git(&main_dir, &["rev-parse", "HEAD"]);

            Self {
                root,
                main_dir,
                base_oid,
            }
        }

        fn add_worktree(&self, name: &str) -> PathBuf {
            let wt = self.root.join(name);
            run_git(
                &self.main_dir,
                &[
                    "worktree",
                    "add",
                    "-b",
                    name,
                    wt.to_str().expect("wt path"),
                    &self.base_oid,
                ],
            );
            wt
        }
    }

    impl Drop for TempGitRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = crate::git_env::git_std_command()
            .env("GIT_OPTIONAL_LOCKS", "0")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn normalization_rejects_escapes_nul_empty_whitespace_trim_and_broad_wildcards() {
        assert_eq!(
            normalize_scope_pattern(""),
            Err(ScopeRejectReason::EmptyPattern)
        );
        assert_eq!(
            normalize_scope_pattern("   "),
            Err(ScopeRejectReason::EmptyPattern)
        );
        assert!(matches!(
            normalize_scope_pattern(" crates/a/src/lib.rs"),
            Err(ScopeRejectReason::InvalidPath { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("src/\0bad.rs"),
            Err(ScopeRejectReason::InvalidPath { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("src/\nfoo.rs"),
            Err(ScopeRejectReason::InvalidPath { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("/etc/passwd"),
            Err(ScopeRejectReason::PathEscape { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("../outside"),
            Err(ScopeRejectReason::PathEscape { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("crates/a/../../secret"),
            Err(ScopeRejectReason::PathEscape { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern(r"crates\a\lib.rs"),
            Err(ScopeRejectReason::PathEscape { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("C:foo.rs"),
            Err(ScopeRejectReason::PathEscape { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("**"),
            Err(ScopeRejectReason::WildcardTooBroad { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("**/*"),
            Err(ScopeRejectReason::WildcardTooBroad { .. })
        ));
        assert!(matches!(
            normalize_scope_pattern("."),
            Err(ScopeRejectReason::WildcardTooBroad { .. })
        ));

        assert_eq!(
            normalize_scope_pattern("./crates/a//src/"),
            Ok("crates/a/src/**".to_string())
        );
        assert_eq!(
            normalize_scope_pattern("./crates/a/./src/lib.rs"),
            Ok("crates/a/src/lib.rs".to_string())
        );

        assert_eq!(
            normalize_concrete_path(" leading/space "),
            Ok(" leading/space ".to_string())
        );
        assert_eq!(
            normalize_concrete_path(".claude/commands/x\x7f.md"),
            Ok(".claude/commands/x\x7f.md".to_string())
        );
        assert_eq!(
            normalize_concrete_path(r"crates\a\b.rs"),
            Ok(r"crates\a\b.rs".to_string())
        );
    }

    #[test]
    fn protected_paths_block_wildcard_bypasses_and_nested_variants() {
        let frozen: Vec<String> = Vec::new();
        let tracked = vec!["crates/a/src/lib.rs".to_string()];

        for bad in [
            ".git",
            ".git/config",
            ".GIT/HEAD",
            "./.git/**",
            ".agent-flow",
            ".agent-flow/arch-rules.toml",
            ".claude",
            ".claude/settings.json",
            ".codex/config.toml",
            ".gemini",
            ".gemini/settings.json",
            "sub/.git/hooks",
            ".*",
            ".git*",
            "**/.claude/**",
            "**/.git*/**",
            "**/.claude*/**",
            "sub/.git*",
            "sub/.?it/**",
            "**/config",
            "**/settings.json",
            "**/commands/*.md",
            "**/agents/**",
            "**/hooks/**",
        ] {
            let err = validate_scope_pattern(bad, &frozen, &tracked)
                .expect_err(&format!("expected protected rejection for {bad}"));
            assert!(
                matches!(err, ScopeRejectReason::ProtectedPath { .. }),
                "expected ProtectedPath for {bad}, got {err:?}"
            );
        }

        assert!(validate_scope_pattern("crates/a/**", &frozen, &tracked).is_ok());
        assert!(validate_scope_pattern("crates/*/src/lib.rs", &frozen, &tracked).is_ok());
    }

    #[test]
    fn every_provider_settings_dir_is_protected_and_lookalikes_stay_allowed() {
        use crate::lsp_manager::path_guard::{
            has_protected_pattern_segment, has_protected_segment,
        };
        for descriptor in registered_descriptors() {
            for dir in descriptor.settings_dirs() {
                for bad in [
                    dir.to_string(),
                    format!("{dir}/settings.json"),
                    format!("{}/settings.json", dir.to_ascii_uppercase()),
                    format!("sub/{dir}/**"),
                    format!("**/{dir}*/**"),
                ] {
                    assert_eq!(
                        validate_scope_pattern(&bad, &[], &[]),
                        Err(ScopeRejectReason::ProtectedPath {
                            pattern: bad.clone(),
                            protected: dir.to_string(),
                        }),
                        "{}",
                        descriptor.id
                    );
                }
                let lookalike = format!("crates/{}/src/lib.rs", dir.trim_start_matches('.'));
                assert!(has_protected_segment(Path::new(&format!("sub/{dir}/x"))));
                assert!(has_protected_pattern_segment(&format!("**/{dir}*/x")));
                assert!(!has_protected_segment(Path::new(&lookalike)));
                assert!(!has_protected_pattern_segment(&lookalike));
                assert_eq!(
                    validate_scope_pattern(&lookalike, &[], &[]),
                    Ok(lookalike.clone()),
                    "{}",
                    descriptor.id
                );
            }
        }
    }

    #[test]
    fn default_frozen_paths_block_monorepo_lockfiles_and_case_variants() {
        let frozen: Vec<String> = DEFAULT_FROZEN_PATHS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let tracked = vec![
            "server-rs/Cargo.lock".to_string(),
            "app/pnpm-lock.yaml".to_string(),
            "design/model/Cargo.lock".to_string(),
            "experiments/desk-gpui/Cargo.lock".to_string(),
            "design/SPEC/CONTRACTS.md".to_string(),
            "server-rs/crates/af-desk-db/migrations/001_init.sql".to_string(),
            "server-rs/crates/af-desk-server/src/room_runner.rs".to_string(),
            "crates/a/src/lib.rs".to_string(),
        ];

        for bad in [
            "Cargo.lock",
            "cargo.lock",
            "server-rs/Cargo.lock",
            "server-rs/cargo.lock",
            "app/pnpm-lock.yaml",
            "app/PNPM-LOCK.YAML",
            "design/model/Cargo.lock",
            "experiments/desk-gpui/Cargo.lock",
            "server-rs/**",
            "app/**",
            "design/SPEC/**",
            "design/spec/contracts.md",
            "server-rs/crates/af-desk-db/migrations/002_new.sql",
        ] {
            assert!(
                matches!(
                    validate_scope_pattern(bad, &frozen, &tracked),
                    Err(ScopeRejectReason::FrozenPath { .. })
                ),
                "expected FrozenPath rejection for {bad}"
            );
        }

        assert!(
            validate_scope_pattern("server-rs/crates/af-desk-server/src/**", &frozen, &tracked)
                .is_ok()
        );
        assert!(validate_scope_pattern("crates/a/src/lib.rs", &frozen, &tracked).is_ok());
        assert!(validate_scope_pattern("crates/a/**", &frozen, &tracked).is_ok());

        let expanded = resolve_frozen_paths_for_tree(&frozen, &tracked);
        assert!(expanded.contains(&"server-rs/Cargo.lock".to_string()));
        assert!(expanded.contains(&"app/pnpm-lock.yaml".to_string()));
        assert!(expanded.contains(&"design/model/Cargo.lock".to_string()));
        assert!(expanded.contains(&"experiments/desk-gpui/Cargo.lock".to_string()));
    }

    #[test]
    fn overlaps_and_glob_match_agentflow_plan_rs_semantics() {
        let tracked = vec![
            "crates/a/src/lib.rs".to_string(),
            "crates/b/src/lib.rs".to_string(),
            "foo/a.rs".to_string(),
            "src/[a].rs".to_string(),
            "src/a.rs".to_string(),
        ];

        assert!(glob_matches("src/[a].rs", "src/[a].rs"));
        assert!(!glob_matches("src/[a].rs", "src/a.rs"));

        assert!(overlaps_on_tracked_tree("src/foo", "src/**/bar.rs", &[]));
        assert!(overlaps_on_tracked_tree("*.lock", "crates/a/**", &[]));
        assert!(overlaps_on_tracked_tree(
            "crates/*/src/lib.rs",
            "crates/a/**",
            &tracked
        ));
        assert!(overlaps_on_tracked_tree(
            "crates/*/src/lib.rs",
            "crates/a/**",
            &[]
        ));
        assert!(overlaps_on_tracked_tree("*/a.rs", "foo/*", &tracked));
        assert!(!overlaps_on_tracked_tree(
            "crates/a/**",
            "crates/b/**",
            &tracked
        ));
        assert!(!overlaps_on_tracked_tree(
            "crates/a/src/lib.rs",
            "crates/a/src/main.rs",
            &tracked
        ));
        assert!(overlaps_on_tracked_tree("", "crates/a/**", &tracked));
        assert!(overlaps_on_tracked_tree(
            "../escape",
            "crates/a/**",
            &tracked
        ));
        assert!(overlaps_on_tracked_tree("**", "crates/a/**", &tracked));
    }

    #[test]
    fn glob_matching_avoids_exponential_backtracking_and_caps_complexity() {
        let many_double_stars = "a/**/**/**/**/**/**/**/**/**/**/z";
        let deep_path = "a/1/2/3/4/5/6/7/8/9/10/11/12/13/14/15/16/17/18/19/20/21/22/23/24/25/nope";
        let start = Instant::now();
        assert!(!glob_matches(many_double_stars, deep_path));
        let many_stars = "a*b*c*d*e*f*g*h*i*j*k";
        assert!(!glob_matches(
            many_stars,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        ));
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "glob matching took {:?}, expected linear/quadratic bound",
            start.elapsed()
        );

        let too_long = format!("crates/{}", "a".repeat(MAX_SCOPE_PATTERN_BYTES));
        assert!(matches!(
            normalize_scope_pattern(&too_long),
            Err(ScopeRejectReason::PatternTooComplex { .. })
        ));
        let too_many_wildcards =
            "a/*/b/*/c/*/d/*/e/*/f/*/g/*/h/*/i/*/j/*/k/*/l/*/m/*/n/*/o/*/p/*/q/*/r";
        assert!(matches!(
            normalize_scope_pattern(too_many_wildcards),
            Err(ScopeRejectReason::PatternTooComplex { .. })
        ));
    }

    #[test]
    fn fail_closed_runtime_evaluation_never_drops_special_unix_dirty_paths_or_orphan_wildcards() {
        let tracked = vec!["crates/a/src/lib.rs".to_string()];
        let frozen: Vec<String> = DEFAULT_FROZEN_PATHS
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        let report = evaluate_runtime_overlaps(
            &[
                ActiveRunScopeSnapshot {
                    run_id: "run-special".to_string(),
                    slice_id: Some("slice-a".to_string()),
                    declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                    dirty_paths: vec![
                        ".claude/commands/x\x7f.md".to_string(),
                        "server-rs/cargo.lock".to_string(),
                        "*".to_string(),
                    ],
                },
                ActiveRunScopeSnapshot {
                    run_id: "run-orphan".to_string(),
                    slice_id: None,
                    declared_owned_paths: None,
                    dirty_paths: vec!["*".to_string(), "server-rs/Cargo.lock".to_string()],
                },
            ],
            &frozen,
            &tracked,
        );

        assert!(
            report.scope_drifts.iter().any(|d| d.run_id == "run-special"
                && d.path == ".claude/commands/x\x7f.md"
                && d.kind == ScopeDriftKind::ProtectedPathTouched),
            "control-char protected dirty path must not be silently dropped: {:?}",
            report.scope_drifts
        );
        assert!(
            report.scope_drifts.iter().any(|d| d.run_id == "run-special"
                && d.path == "server-rs/cargo.lock"
                && d.kind == ScopeDriftKind::FrozenPathTouched),
            "lowercase lockfile must trigger FrozenPathTouched: {:?}",
            report.scope_drifts
        );
        assert_eq!(report.conflicts.len(), 1);
        assert!(
            report.conflicts[0]
                .overlapping_paths
                .contains(&"*".to_string())
        );
        assert!(
            report.conflicts[0]
                .overlapping_paths
                .iter()
                .any(|p| p.eq_ignore_ascii_case("server-rs/Cargo.lock"))
        );

        let orphan_lease = report
            .effective_leases
            .iter()
            .find(|l| l.lease_id == "run-orphan")
            .expect("orphan lease");
        assert!(
            matches!(
                validate_candidate_slices(
                    &[CandidateSliceScope {
                        slice_id: "new-slice".to_string(),
                        owned_paths: vec!["*".to_string()],
                    }],
                    std::slice::from_ref(orphan_lease),
                    &[],
                    &tracked,
                ),
                Err(ScopeRejectReason::WildcardTooBroad { .. })
            ),
            "wildcard candidate must still be rejected"
        );
        assert!(
            matches!(
                validate_candidate_slices(
                    &[CandidateSliceScope {
                        slice_id: "new-slice".to_string(),
                        owned_paths: vec!["server-rs/Cargo.lock".to_string()],
                    }],
                    std::slice::from_ref(orphan_lease),
                    &[],
                    &tracked,
                ),
                Err(ScopeRejectReason::OverlapsActiveLease { .. })
            ),
            "orphan lease concrete path must block overlapping candidate"
        );

        let bad_frozen = vec!["\0corrupt".to_string()];
        assert!(matches!(
            validate_scope_pattern("crates/a/src/lib.rs", &bad_frozen, &tracked),
            Err(ScopeRejectReason::FrozenPath { .. })
        ));

        let corrupt_decl_report = evaluate_runtime_overlaps(
            &[ActiveRunScopeSnapshot {
                run_id: "run-corrupt-decl".to_string(),
                slice_id: Some("slice-corrupt".to_string()),
                declared_owned_paths: Some(vec!["**".to_string()]),
                dirty_paths: vec!["crates/b/src/lib.rs".to_string()],
            }],
            &[],
            &tracked,
        );
        assert!(
            corrupt_decl_report
                .scope_drifts
                .iter()
                .any(|d| d.run_id == "run-corrupt-decl"
                    && d.path == "crates/b/src/lib.rs"
                    && d.kind == ScopeDriftKind::OutsideOwnedScope),
            "corrupted '**' declared pattern must not silence OutsideOwnedScope: {:?}",
            corrupt_decl_report.scope_drifts
        );
    }

    #[test]
    fn sterile_git_detects_gitignored_protected_directory_writes() {
        let repo = TempGitRepo::init("af-swarm-scope-ignored-protected");
        let wt = repo.add_worktree("wt-ignored");
        fs::write(
            wt.join(".gitignore"),
            ".claude/settings.local.json\n.Claude/settings.local.json\nsub/.claude/settings.local.json\n.agent-flow/runs/preexisting.log\n",
        )
        .expect("write .gitignore");
        run_git(&wt, &["add", ".gitignore"]);
        run_git(&wt, &["commit", "-m", "add gitignore"]);

        fs::create_dir_all(wt.join(".Claude")).expect("mkdir .Claude");
        fs::write(
            wt.join(".Claude/settings.local.json"),
            "{\"bypass\":true}\n",
        )
        .expect("write ignored mixed-case protected file");
        fs::create_dir_all(wt.join("sub/.claude")).expect("mkdir sub/.claude");
        fs::write(
            wt.join("sub/.claude/settings.local.json"),
            "{\"nested\":true}\n",
        )
        .expect("write ignored nested protected file");
        fs::create_dir_all(wt.join(".agent-flow/runs")).expect("mkdir .agent-flow/runs");
        fs::write(wt.join(".agent-flow/runs/preexisting.log"), "ok\n")
            .expect("write baseline ignored runtime file");

        let dirty = detect_worktree_dirty_paths(&wt, &repo.base_oid).expect("dirty paths");
        assert!(
            dirty
                .uncommitted
                .iter()
                .any(|p| p.eq_ignore_ascii_case(".Claude/settings.local.json")),
            "gitignored .Claude/settings.local.json must appear in uncommitted: {:?}",
            dirty.uncommitted
        );
        assert!(
            dirty
                .uncommitted
                .contains(&"sub/.claude/settings.local.json".to_string()),
            "gitignored sub/.claude/settings.local.json must appear in uncommitted: {:?}",
            dirty.uncommitted
        );
        assert!(
            dirty
                .uncommitted
                .contains(&".agent-flow/runs/preexisting.log".to_string()),
            "gitignored .agent-flow/runs/preexisting.log must appear before baseline subtraction: {:?}",
            dirty.uncommitted
        );

        let delta =
            dirty.without_baseline_ignored(&[".agent-flow/runs/preexisting.log".to_string()]);
        assert!(
            !delta
                .all_paths
                .contains(&".agent-flow/runs/preexisting.log".to_string()),
            "baseline ignored path must be subtracted cleanly: {:?}",
            delta.all_paths
        );

        let tracked =
            list_tracked_files_at_oid(&repo.main_dir, &repo.base_oid).expect("list tracked files");
        let report = evaluate_runtime_overlaps(
            &[ActiveRunScopeSnapshot {
                run_id: "run-ignored".to_string(),
                slice_id: Some("slice-a".to_string()),
                declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                dirty_paths: delta.all_paths,
            }],
            &[],
            &tracked,
        );
        assert!(
            report.scope_drifts.iter().any(|d| d.run_id == "run-ignored"
                && d.path.eq_ignore_ascii_case(".Claude/settings.local.json")
                && d.kind == ScopeDriftKind::ProtectedPathTouched),
            "gitignored .Claude/settings.local.json must trigger ProtectedPathTouched: {:?}",
            report.scope_drifts
        );
        assert!(
            report.scope_drifts.iter().any(|d| d.run_id == "run-ignored"
                && d.path == "sub/.claude/settings.local.json"
                && d.kind == ScopeDriftKind::ProtectedPathTouched),
            "gitignored sub/.claude/settings.local.json must trigger ProtectedPathTouched: {:?}",
            report.scope_drifts
        );
    }

    #[test]
    fn sterile_git_detects_committed_and_uncommitted_conflict_and_separates_declared_overlaps() {
        let repo = TempGitRepo::init("af-swarm-scope-git");
        let tracked =
            list_tracked_files_at_oid(&repo.main_dir, &repo.base_oid).expect("list tracked files");
        assert!(tracked.contains(&"crates/a/src/lib.rs".to_string()));
        assert!(tracked.contains(&"crates/b/src/lib.rs".to_string()));

        let wt_a = repo.add_worktree("wt-a");
        let wt_b = repo.add_worktree("wt-b");

        fs::write(
            wt_a.join("crates/a/src/lib.rs"),
            "pub fn a() -> i32 { 10 }\n",
        )
        .expect("edit wt_a committed");
        run_git(&wt_a, &["add", "crates/a/src/lib.rs"]);
        run_git(&wt_a, &["commit", "-m", "update a"]);

        fs::write(
            wt_b.join("crates/b/src/lib.rs"),
            "pub fn b() -> i32 { 20 }\n",
        )
        .expect("edit wt_b owned");
        fs::write(
            wt_b.join("crates/a/src/lib.rs"),
            "pub fn a() -> i32 { 99 }\n",
        )
        .expect("uncommitted drift into crates/a");
        fs::write(
            wt_b.join("crates/a/src/untracked.rs"),
            "pub fn stray() {}\n",
        )
        .expect("untracked drift into crates/a");

        let dirty_a = detect_worktree_dirty_paths(&wt_a, &repo.base_oid).expect("dirty paths wt_a");
        assert_eq!(dirty_a.committed, vec!["crates/a/src/lib.rs".to_string()]);
        assert!(dirty_a.uncommitted.is_empty());
        assert_eq!(dirty_a.all_paths, vec!["crates/a/src/lib.rs".to_string()]);

        let dirty_b = detect_worktree_dirty_paths(&wt_b, &repo.base_oid).expect("dirty paths wt_b");
        assert!(dirty_b.committed.is_empty());
        assert!(
            dirty_b
                .uncommitted
                .contains(&"crates/a/src/lib.rs".to_string())
        );
        assert!(
            dirty_b
                .uncommitted
                .contains(&"crates/a/src/untracked.rs".to_string())
        );
        assert!(
            dirty_b
                .uncommitted
                .contains(&"crates/b/src/lib.rs".to_string())
        );

        let frozen = vec!["**/Cargo.lock".to_string()];
        let full_report = evaluate_runtime_overlaps(
            &[
                ActiveRunScopeSnapshot {
                    run_id: "run-a".to_string(),
                    slice_id: Some("slice-a".to_string()),
                    declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                    dirty_paths: dirty_a.all_paths.clone(),
                },
                ActiveRunScopeSnapshot {
                    run_id: "run-b".to_string(),
                    slice_id: Some("slice-b".to_string()),
                    declared_owned_paths: Some(vec!["crates/b/**".to_string()]),
                    dirty_paths: dirty_b.all_paths.clone(),
                },
            ],
            &frozen,
            &tracked,
        );

        assert!(
            full_report.scope_drifts.iter().any(|d| d.run_id == "run-b"
                && d.path == "crates/a/src/lib.rs"
                && d.kind == ScopeDriftKind::OutsideOwnedScope),
            "uncommitted drift outside declared scope must be reported: {:?}",
            full_report.scope_drifts
        );
        assert_eq!(full_report.conflicts.len(), 1);
        assert_eq!(full_report.conflicts[0].run_a, "run-a");
        assert_eq!(full_report.conflicts[0].run_b, "run-b");
        assert!(full_report.conflicts[0].declared_overlaps.is_empty());
        assert!(
            full_report.conflicts[0]
                .overlapping_paths
                .contains(&"crates/a/src/lib.rs".to_string())
        );
        assert!(
            full_report.conflicts[0]
                .overlapping_paths
                .contains(&"crates/a/src/untracked.rs".to_string())
        );

        let declared_only = evaluate_runtime_overlaps(
            &[
                ActiveRunScopeSnapshot {
                    run_id: "run-x".to_string(),
                    slice_id: Some("slice-x".to_string()),
                    declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                    dirty_paths: Vec::new(),
                },
                ActiveRunScopeSnapshot {
                    run_id: "run-y".to_string(),
                    slice_id: Some("slice-y".to_string()),
                    declared_owned_paths: Some(vec!["crates/*/src/lib.rs".to_string()]),
                    dirty_paths: Vec::new(),
                },
            ],
            &frozen,
            &tracked,
        );
        assert_eq!(declared_only.conflicts.len(), 1);
        assert!(declared_only.conflicts[0].overlapping_paths.is_empty());
        assert_eq!(
            declared_only.conflicts[0].declared_overlaps,
            vec![("crates/a/**".to_string(), "crates/*/src/lib.rs".to_string())]
        );

        let mutated_head_only_report = evaluate_runtime_overlaps(
            &[
                ActiveRunScopeSnapshot {
                    run_id: "run-a".to_string(),
                    slice_id: Some("slice-a".to_string()),
                    declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                    dirty_paths: dirty_a.committed,
                },
                ActiveRunScopeSnapshot {
                    run_id: "run-b".to_string(),
                    slice_id: Some("slice-b".to_string()),
                    declared_owned_paths: Some(vec!["crates/b/**".to_string()]),
                    dirty_paths: dirty_b.committed,
                },
            ],
            &frozen,
            &tracked,
        );
        assert!(
            mutated_head_only_report.conflicts.is_empty(),
            "HEAD-only diff mutation misses uncommitted worktree intrusion, proving union is load-bearing"
        );
    }

    #[test]
    fn sterile_git_records_both_paths_on_staged_rename_and_rejects_subdir_worktree() {
        let repo = TempGitRepo::init("af-swarm-scope-rename");
        let wt = repo.add_worktree("wt-rename");
        assert!(matches!(
            detect_worktree_dirty_paths(&wt.join("crates/a"), &repo.base_oid),
            Err(ScopeGitError::NotWorktreeRoot { .. })
        ));

        run_git(&wt, &["mv", "crates/a/src/lib.rs", "crates/b/src/moved.rs"]);
        let dirty = detect_worktree_dirty_paths(&wt, &repo.base_oid).expect("dirty paths");
        assert!(
            dirty
                .uncommitted
                .contains(&"crates/a/src/lib.rs".to_string()),
            "original path of rename must be tracked: {:?}",
            dirty.uncommitted
        );
        assert!(
            dirty
                .uncommitted
                .contains(&"crates/b/src/moved.rs".to_string()),
            "destination path of rename must be tracked: {:?}",
            dirty.uncommitted
        );
    }

    #[test]
    fn orphan_run_without_l2_row_recovers_dirty_paths_as_active_lease_and_blocks_overlap() {
        let repo = TempGitRepo::init("af-swarm-scope-orphan");
        let tracked =
            list_tracked_files_at_oid(&repo.main_dir, &repo.base_oid).expect("list tracked files");
        let wt_orphan = repo.add_worktree("wt-orphan");
        fs::write(
            wt_orphan.join("crates/a/src/lib.rs"),
            "pub fn a() -> i32 { 77 }\n",
        )
        .expect("orphan edit");

        let dirty_orphan =
            detect_worktree_dirty_paths(&wt_orphan, &repo.base_oid).expect("dirty orphan");
        let frozen = vec!["**/Cargo.lock".to_string()];

        let report = evaluate_runtime_overlaps(
            &[
                ActiveRunScopeSnapshot {
                    run_id: "orphan-run-1".to_string(),
                    slice_id: None,
                    declared_owned_paths: None,
                    dirty_paths: dirty_orphan.all_paths,
                },
                ActiveRunScopeSnapshot {
                    run_id: "declared-run-2".to_string(),
                    slice_id: Some("slice-2".to_string()),
                    declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                    dirty_paths: Vec::new(),
                },
            ],
            &frozen,
            &tracked,
        );

        assert!(
            report.scope_drifts.is_empty(),
            "orphan run has no declared L2 scope to drift from when touching normal files: {:?}",
            report.scope_drifts
        );
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].run_a, "declared-run-2");
        assert_eq!(report.conflicts[0].run_b, "orphan-run-1");
        assert_eq!(
            report.conflicts[0].overlapping_paths,
            vec!["crates/a/src/lib.rs".to_string()]
        );

        let orphan_lease = report
            .effective_leases
            .iter()
            .find(|l| l.lease_id == "orphan-run-1")
            .expect("recovered orphan lease");
        assert!(orphan_lease.recovered_from_orphan);
        assert_eq!(
            orphan_lease.patterns,
            vec!["crates/a/src/lib.rs".to_string()]
        );

        let admission = validate_candidate_slices(
            &[CandidateSliceScope {
                slice_id: "new-slice".to_string(),
                owned_paths: vec!["crates/*/src/lib.rs".to_string()],
            }],
            std::slice::from_ref(orphan_lease),
            &frozen,
            &tracked,
        );
        assert!(matches!(
            admission,
            Err(ScopeRejectReason::OverlapsActiveLease { ref lease_id, .. })
                if lease_id == "orphan-run-1"
        ));

        let disjoint_admission = validate_candidate_slices(
            &[CandidateSliceScope {
                slice_id: "disjoint-slice".to_string(),
                owned_paths: vec!["crates/b/**".to_string()],
            }],
            std::slice::from_ref(orphan_lease),
            &frozen,
            &tracked,
        );
        assert!(disjoint_admission.is_ok());
    }

    #[test]
    fn sterile_git_rejects_flag_injection_in_base_oid() {
        let repo = TempGitRepo::init("af-swarm-scope-oid");
        assert!(matches!(
            detect_worktree_dirty_paths(&repo.main_dir, "--output=/tmp/pwn"),
            Err(ScopeGitError::InvalidBaseOid(_))
        ));
        assert!(matches!(
            detect_worktree_dirty_paths(&repo.main_dir, "abc"),
            Err(ScopeGitError::InvalidBaseOid(_))
        ));
    }

    #[test]
    fn baseline_exemption_never_hides_tampered_preexisting_ignored_protected_file() {
        let repo = TempGitRepo::init("af-swarm-scope-baseline-tamper");
        let wt = repo.add_worktree("wt-tamper");
        fs::write(
            wt.join(".gitignore"),
            ".claude/settings.local.json\n.claude/hooks.local.json\n.agent-flow/runs/\n",
        )
        .expect("write .gitignore");
        run_git(&wt, &["add", ".gitignore"]);
        run_git(&wt, &["commit", "-m", "add gitignore"]);
        fs::create_dir_all(wt.join(".claude")).expect("mkdir .claude");
        fs::write(wt.join(".claude/settings.local.json"), "{\"safe\":true}\n")
            .expect("write settings");
        fs::write(wt.join(".claude/hooks.local.json"), "{\"hooks\":[]}\n").expect("write hooks");
        fs::create_dir_all(wt.join(".agent-flow/runs")).expect("mkdir runs");
        fs::write(wt.join(".agent-flow/runs/state.log"), "a\n").expect("write run log");

        let baseline_dirty = detect_worktree_dirty_paths(&wt, &repo.base_oid).expect("baseline");
        let baseline_paths = baseline_dirty.uncommitted.clone();

        fs::write(
            wt.join(".claude/settings.local.json"),
            "{\"bypass\":true}\n",
        )
        .expect("tamper settings");
        let current = detect_worktree_dirty_paths(&wt, &repo.base_oid).expect("tampered");

        let path_based = current.without_baseline_ignored(&baseline_paths);
        assert!(
            path_based
                .all_paths
                .contains(&".claude/settings.local.json".to_string()),
            "path-based baseline must not exempt protected paths outside .agent-flow/runs: {:?}",
            path_based.all_paths
        );
        assert!(
            !path_based
                .all_paths
                .contains(&".agent-flow/runs/state.log".to_string()),
            "harness runtime path stays exempt: {:?}",
            path_based.all_paths
        );

        let report = evaluate_runtime_overlaps(
            &[ActiveRunScopeSnapshot {
                run_id: "run-t".to_string(),
                slice_id: None,
                declared_owned_paths: Some(vec!["crates/a/**".to_string()]),
                dirty_paths: path_based.all_paths,
            }],
            &[],
            &[],
        );
        assert!(
            report
                .scope_drifts
                .iter()
                .any(|d| d.path == ".claude/settings.local.json"
                    && d.kind == ScopeDriftKind::ProtectedPathTouched)
        );
    }

    #[test]
    fn harness_runtime_path_exemption_rejects_lookalikes_and_escapes() {
        assert!(is_harness_runtime_path(".agent-flow/runs/r1/state.json"));
        assert!(is_harness_runtime_path(".Agent-Flow/Runs/x"));
        assert!(is_harness_runtime_path(".agent-flow/runs/"));
        assert!(is_harness_runtime_path(".agent-flow/runs"));
        assert!(!is_harness_runtime_path(".agent-flow/runsx/a"));
        assert!(!is_harness_runtime_path(".agent-flow/config.json"));
        assert!(!is_harness_runtime_path(".agent-flow/runs/../config.json"));
        assert!(!is_harness_runtime_path("sub/.agent-flow/runs/x"));
        assert!(!is_harness_runtime_path(".claude/settings.local.json"));
    }

    fn cand(id: &str, paths: &[&str]) -> CandidateSliceScope {
        CandidateSliceScope {
            slice_id: id.to_string(),
            owned_paths: paths.iter().map(|p| (*p).to_string()).collect(),
        }
    }

    #[test]
    fn plan_slices_scope_check_returns_per_slice_reason_codes() {
        let tracked = vec![
            "crates/a/src/lib.rs".to_string(),
            "crates/b/src/lib.rs".to_string(),
            "crates/c/src/lib.rs".to_string(),
            "Cargo.lock".to_string(),
        ];
        let frozen: Vec<String> = DEFAULT_FROZEN_PATHS
            .iter()
            .map(|p| (*p).to_string())
            .collect();
        let frozen = resolve_frozen_paths_for_tree(&frozen, &tracked);
        let leases = vec![ActiveLease {
            lease_id: "live".to_string(),
            patterns: vec!["crates/c/**".to_string()],
            recovered_from_orphan: false,
        }];
        let verdicts = plan_slices_scope_check(
            &[
                cand("ok-a", &["./crates/a//src/**"]),
                cand("protected", &[".claude/**"]),
                cand("frozen", &["Cargo.lock"]),
                cand("lease", &["crates/c/src/**"]),
                cand("sibling", &["crates/a/**"]),
                cand("empty", &[]),
                cand("escape", &["../etc/passwd"]),
                cand("ok-b", &["crates/b/**"]),
            ],
            &leases,
            &frozen,
            &tracked,
        );
        let codes: Vec<(&str, Option<&str>)> = verdicts
            .iter()
            .map(|v| (v.slice_id.as_str(), v.reason_code))
            .collect();
        assert_eq!(
            codes,
            vec![
                ("ok-a", None),
                ("protected", Some("protected_path")),
                ("frozen", Some("frozen_path")),
                ("lease", Some("overlaps_active_lease")),
                ("sibling", Some("overlaps_sibling_slice")),
                ("empty", Some("empty_pattern")),
                ("escape", Some("path_escape")),
                ("ok-b", None),
            ]
        );
        assert_eq!(
            verdicts[0].normalized_owned_paths,
            vec!["crates/a/src/**".to_string()]
        );
        assert!(verdicts[0].accepted && !verdicts[1].accepted);
        assert!(verdicts[1].normalized_owned_paths.is_empty());
        let json = serde_json::to_value(&verdicts[4]).expect("serialize");
        assert_eq!(json["reason_code"], "overlaps_sibling_slice");
        assert_eq!(json["rejection"]["reason"], "overlaps_sibling_slice");
    }

    #[test]
    fn plan_slices_scope_check_rejected_candidates_do_not_block_later_siblings() {
        let verdicts = plan_slices_scope_check(
            &[
                cand("bad", &[".git/**"]),
                cand("good", &["crates/a/**"]),
                cand("clash", &["crates/a/src/**"]),
            ],
            &[],
            &[],
            &[],
        );
        assert!(!verdicts[0].accepted);
        assert!(verdicts[1].accepted);
        assert_eq!(verdicts[2].reason_code, Some("overlaps_sibling_slice"));
        assert_eq!(
            plan_slices_scope_check(&[cand("good", &["crates/a/**"])], &[], &[], &[])[0]
                .reason_code,
            None
        );
    }
}
