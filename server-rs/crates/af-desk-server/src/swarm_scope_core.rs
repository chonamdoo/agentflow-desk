use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Top-level repository directories permanently blocked from swarm slice ownership.
pub const PROTECTED_ROOT_DIRS: [&str; 5] = [".git", ".agent-flow", ".claude", ".codex", ".gemini"];

/// Recommended default board-wide frozen paths (lockfiles, migrations, generated outputs, contracts).
pub const DEFAULT_FROZEN_PATHS: [&str; 9] = [
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "design/SPEC/CONTRACTS.md",
    "server-rs/crates/af-desk-db/migrations/**",
    "app/apps/web/src/generated/**",
];

/// Reason a declared slice scope pattern or batch is rejected before admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ScopeRejectReason {
    #[error("scope pattern must not be empty")]
    EmptyPattern,
    #[error("scope pattern contains invalid characters: {pattern}")]
    InvalidPath { pattern: String },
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
    #[error("failed to execute git {subcommand}: {source}")]
    Spawn {
        subcommand: &'static str,
        #[source]
        source: std::io::Error,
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
}

/// Aggregated result of evaluating runtime scope drift, recovered leases, and pairwise conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeOverlapReport {
    pub scope_drifts: Vec<ScopeDrift>,
    pub conflicts: Vec<RuntimeConflict>,
    pub effective_leases: Vec<ActiveLease>,
}

/// Normalizes a repository-relative path or glob pattern and rejects escapes or unbounded wildcards.
pub fn normalize_scope_pattern(raw: &str) -> Result<String, ScopeRejectReason> {
    if raw.contains('\0') || raw.chars().any(char::is_control) {
        return Err(ScopeRejectReason::InvalidPath {
            pattern: raw.to_string(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ScopeRejectReason::EmptyPattern);
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') || has_windows_drive_prefix(trimmed) {
        return Err(ScopeRejectReason::PathEscape {
            pattern: raw.to_string(),
        });
    }

    let trailing_slash = trimmed.ends_with('/');
    let mut segments: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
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
        return Err(ScopeRejectReason::WildcardTooBroad {
            pattern: raw.to_string(),
        });
    }
    if trailing_slash && segments.last() != Some(&"**") {
        segments.push("**");
    }

    let normalized = segments.join("/");
    if is_unbounded_wildcard(&segments) {
        return Err(ScopeRejectReason::WildcardTooBroad {
            pattern: normalized,
        });
    }
    Ok(normalized)
}

/// Normalizes a concrete repository-relative file path from git output.
pub fn normalize_concrete_path(raw: &str) -> Result<String, ScopeRejectReason> {
    if raw.contains('\0') || raw.chars().any(char::is_control) {
        return Err(ScopeRejectReason::InvalidPath {
            pattern: raw.to_string(),
        });
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ScopeRejectReason::EmptyPattern);
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') || has_windows_drive_prefix(trimmed) {
        return Err(ScopeRejectReason::PathEscape {
            pattern: raw.to_string(),
        });
    }
    let mut segments: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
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

fn is_unbounded_wildcard(segments: &[&str]) -> bool {
    segments.iter().all(|seg| matches!(*seg, "**" | "*"))
}

fn has_glob_meta(segment: &str) -> bool {
    segment.contains(['*', '?', '['])
}

fn literal_prefix_segments(pattern: &str) -> Vec<&str> {
    pattern
        .split('/')
        .filter(|seg| !seg.is_empty())
        .take_while(|seg| !has_glob_meta(seg))
        .collect()
}

fn pattern_has_glob(pattern: &str) -> bool {
    pattern.split('/').any(has_glob_meta)
}

fn char_bracket_matches(bracket_bytes: &[u8], target: u8, case_insensitive: bool) -> bool {
    let (negated, body) = match bracket_bytes.first() {
        Some(b'!' | b'^') => (true, &bracket_bytes[1..]),
        _ => (false, bracket_bytes),
    };
    let fold = |b: u8| {
        if case_insensitive {
            b.to_ascii_lowercase()
        } else {
            b
        }
    };
    let t = fold(target);
    let mut matched = false;
    let mut i = 0usize;
    while i < body.len() {
        if i + 2 < body.len() && body[i + 1] == b'-' {
            let lo = fold(body[i]);
            let hi = fold(body[i + 2]);
            if lo <= t && t <= hi {
                matched = true;
            }
            i += 3;
        } else {
            if fold(body[i]) == t {
                matched = true;
            }
            i += 1;
        }
    }
    if negated { !matched } else { matched }
}

fn glob_segment_matches_inner(p: &[u8], n: &[u8], case_insensitive: bool) -> bool {
    match (p.first(), n.first()) {
        (None, None) => true,
        (Some(b'*'), _) => {
            glob_segment_matches_inner(&p[1..], n, case_insensitive)
                || (!n.is_empty() && glob_segment_matches_inner(p, &n[1..], case_insensitive))
        }
        (Some(b'?'), Some(_)) => glob_segment_matches_inner(&p[1..], &n[1..], case_insensitive),
        (Some(b'['), Some(&nc)) => {
            if let Some(close) = p[1..].iter().position(|&b| b == b']') {
                let bracket_slice = &p[1..1 + close];
                if !bracket_slice.is_empty()
                    && char_bracket_matches(bracket_slice, nc, case_insensitive)
                {
                    return glob_segment_matches_inner(&p[2 + close..], &n[1..], case_insensitive);
                }
                return false;
            }
            if nc == b'[' {
                glob_segment_matches_inner(&p[1..], &n[1..], case_insensitive)
            } else {
                false
            }
        }
        (Some(&a), Some(&b)) => {
            let eq = if case_insensitive {
                a.eq_ignore_ascii_case(&b)
            } else {
                a == b
            };
            eq && glob_segment_matches_inner(&p[1..], &n[1..], case_insensitive)
        }
        _ => false,
    }
}

fn glob_parts_matches(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| glob_parts_matches(rest, &path[skip..])),
        Some((head, rest)) => path.split_first().is_some_and(|(p, tail)| {
            glob_segment_matches_inner(head.as_bytes(), p.as_bytes(), false)
                && glob_parts_matches(rest, tail)
        }),
    }
}

/// Returns `true` when repository-relative `path` matches glob `pattern`.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let expanded = match pattern.strip_suffix('/') {
        Some(dir) => format!("{dir}/**"),
        None => pattern.to_owned(),
    };
    let pat_parts: Vec<&str> = expanded.split('/').filter(|s| !s.is_empty()).collect();
    let path_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pat_parts.is_empty() || path_parts.is_empty() {
        return false;
    }
    glob_parts_matches(&pat_parts, &path_parts)
}

/// Returns the first protected root touched by a normalized pattern or concrete path, if any.
pub fn find_protected_root_hit(pattern_or_path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = pattern_or_path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let first = *parts.first()?;
    for &protected in &PROTECTED_ROOT_DIRS {
        if parts.iter().any(|seg| seg.eq_ignore_ascii_case(protected)) {
            return Some(protected);
        }
        if first != "**" && glob_segment_matches_inner(first.as_bytes(), protected.as_bytes(), true)
        {
            return Some(protected);
        }
    }
    None
}

/// Checks whether two patterns overlap by literal prefix containment or tracked-tree match.
pub fn overlaps_on_tracked_tree(a: &str, b: &str, tracked_files: &[String]) -> bool {
    let Ok(na) = normalize_scope_pattern(a) else {
        return false;
    };
    let Ok(nb) = normalize_scope_pattern(b) else {
        return false;
    };
    overlaps_normalized(&na, &nb, tracked_files)
}

fn overlaps_normalized(a: &str, b: &str, tracked_files: &[String]) -> bool {
    if tracked_files.iter().any(|file| {
        let normalized = normalize_concrete_path(file).unwrap_or_else(|_| file.clone());
        glob_matches(a, &normalized) && glob_matches(b, &normalized)
    }) {
        return true;
    }

    let a_glob = pattern_has_glob(a);
    let b_glob = pattern_has_glob(b);
    let pa = literal_prefix_segments(a);
    let pb = literal_prefix_segments(b);

    match (a_glob, b_glob) {
        (false, false) => {
            let n = pa.len().min(pb.len());
            n > 0 && pa[..n] == pb[..n]
        }
        (true, false) => concrete_overlaps_glob(b, &pb, a, &pa),
        (false, true) => concrete_overlaps_glob(a, &pa, b, &pb),
        (true, true) => {
            if !pa.is_empty() && !pb.is_empty() {
                let n = pa.len().min(pb.len());
                return pa[..n] == pb[..n];
            }
            wildcard_leading_overlap(a, &pa, b, &pb)
        }
    }
}

fn concrete_overlaps_glob(
    concrete: &str,
    concrete_parts: &[&str],
    glob_pat: &str,
    glob_prefix: &[&str],
) -> bool {
    if glob_matches(glob_pat, concrete) {
        return true;
    }
    !glob_prefix.is_empty()
        && concrete_parts.len() <= glob_prefix.len()
        && glob_prefix[..concrete_parts.len()] == *concrete_parts
}

fn wildcard_leading_overlap(a: &str, pa: &[&str], b: &str, pb: &[&str]) -> bool {
    let a_first = a.split('/').next().unwrap_or("");
    let b_first = b.split('/').next().unwrap_or("");
    if a_first == "**" || b_first == "**" {
        return true;
    }
    if pa.is_empty() && !pb.is_empty() {
        return glob_segment_matches_inner(a_first.as_bytes(), pb[0].as_bytes(), false);
    }
    if pb.is_empty() && !pa.is_empty() {
        return glob_segment_matches_inner(b_first.as_bytes(), pa[0].as_bytes(), false);
    }
    true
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
        let concrete = normalize_concrete_path(file).ok()?;
        if glob_matches(&normalized, &concrete) {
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
        let Ok(norm_frozen) = normalize_scope_pattern(frozen) else {
            continue;
        };
        if overlaps_normalized(&normalized, &norm_frozen, tracked_files) {
            return Err(ScopeRejectReason::FrozenPath {
                pattern: normalized,
                frozen: norm_frozen,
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
                    let Ok(norm_lease) = normalize_scope_pattern(lease_pat) else {
                        continue;
                    };
                    if overlaps_normalized(&norm, &norm_lease, tracked_files) {
                        return Err(ScopeRejectReason::OverlapsActiveLease {
                            pattern: norm,
                            lease_id: lease.lease_id.clone(),
                            lease_pattern: norm_lease,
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
                    if overlaps_normalized(pat_a, pat_b, tracked_files) {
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

fn run_sterile_git(
    worktree: &Path,
    subcommand: &'static str,
    args: &[&str],
) -> Result<Vec<u8>, ScopeGitError> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .arg("-C")
        .arg(worktree)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            subcommand,
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = cmd
        .output()
        .map_err(|source| ScopeGitError::Spawn { subcommand, source })?;
    if !output.status.success() {
        return Err(ScopeGitError::CommandFailed {
            subcommand,
            status: output.status.code().unwrap_or(-1),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(output.stdout)
}

fn parse_nul_path_list(bytes: &[u8]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in bytes.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let raw = String::from_utf8_lossy(entry);
        let normalized = normalize_concrete_path(&raw).unwrap_or_else(|_| raw.into_owned());
        out.insert(normalized);
    }
    out
}

fn parse_porcelain_v1_z(bytes: &[u8]) -> BTreeSet<String> {
    let tokens: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut out = BTreeSet::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        i += 1;
        if tok.len() < 4 || tok[2] != b' ' {
            continue;
        }
        let x = tok[0];
        let y = tok[1];
        let path_raw = String::from_utf8_lossy(&tok[3..]);
        let path = normalize_concrete_path(&path_raw).unwrap_or_else(|_| path_raw.into_owned());
        if !path.is_empty() {
            out.insert(path);
        }
        if (matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C')) && i < tokens.len() {
            let orig_raw = String::from_utf8_lossy(tokens[i]);
            i += 1;
            let orig = normalize_concrete_path(&orig_raw).unwrap_or_else(|_| orig_raw.into_owned());
            if !orig.is_empty() {
                out.insert(orig);
            }
        }
    }
    out
}

/// Lists tracked repository paths at `base_oid` using sterile git.
pub fn list_tracked_files_at_oid(
    repo: &Path,
    base_oid: &str,
) -> Result<Vec<String>, ScopeGitError> {
    let oid = validate_base_oid(base_oid)?;
    let stdout = run_sterile_git(repo, "ls-tree", &["-r", "--name-only", "-z", oid])?;
    Ok(parse_nul_path_list(&stdout).into_iter().collect())
}

/// Measures committed (`base_oid..HEAD`) and uncommitted (`status --porcelain=v1 -z -uall`) paths via sterile git.
pub fn detect_worktree_dirty_paths(
    worktree: &Path,
    base_oid: &str,
) -> Result<WorktreeDirtyPaths, ScopeGitError> {
    let oid = validate_base_oid(base_oid)?;
    let rev_range = format!("{oid}..HEAD");
    let diff_stdout = run_sterile_git(
        worktree,
        "diff",
        &["--name-only", "--no-renames", "-z", &rev_range],
    )?;
    let status_stdout = run_sterile_git(worktree, "status", &["--porcelain=v1", "-z", "-uall"])?;

    let committed_set = parse_nul_path_list(&diff_stdout);
    let uncommitted_set = parse_porcelain_v1_z(&status_stdout);
    let mut all_set = BTreeSet::new();
    all_set.extend(committed_set.iter().cloned());
    all_set.extend(uncommitted_set.iter().cloned());

    Ok(WorktreeDirtyPaths {
        committed: committed_set.into_iter().collect(),
        uncommitted: uncommitted_set.into_iter().collect(),
        all_paths: all_set.into_iter().collect(),
    })
}

/// Evaluates runtime scope drifts, orphan-run lease recovery, and pairwise active-run conflicts.
pub fn evaluate_runtime_overlaps(
    runs: &[ActiveRunScopeSnapshot],
    frozen_paths: &[String],
    tracked_files: &[String],
) -> RuntimeOverlapReport {
    let normalized_frozen: Vec<String> = frozen_paths
        .iter()
        .filter_map(|p| normalize_scope_pattern(p).ok())
        .collect();

    let mut drift_set: BTreeSet<ScopeDrift> = BTreeSet::new();
    let mut effective_leases: Vec<ActiveLease> = Vec::with_capacity(runs.len());
    let mut per_run_dirty: Vec<BTreeSet<String>> = Vec::with_capacity(runs.len());
    let mut per_run_declared: Vec<Option<Vec<String>>> = Vec::with_capacity(runs.len());

    for run in runs {
        let dirty: BTreeSet<String> = run
            .dirty_paths
            .iter()
            .filter_map(|p| normalize_concrete_path(p).ok())
            .collect();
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
            if normalized_frozen
                .iter()
                .any(|f| overlaps_normalized(path, f, tracked_files))
            {
                drift_set.insert(ScopeDrift {
                    run_id: run.run_id.clone(),
                    slice_id: run.slice_id.clone(),
                    path: path.clone(),
                    kind: ScopeDriftKind::FrozenPathTouched,
                });
            }
            if let Some(ref owned) = declared
                && !owned.iter().any(|pat| glob_matches(pat, path))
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
        per_run_declared.push(declared);
    }

    let mut conflict_map: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for i in 0..runs.len() {
        for j in (i + 1)..runs.len() {
            if runs[i].run_id == runs[j].run_id {
                continue;
            }
            let mut overlaps = BTreeSet::new();
            for p in &per_run_dirty[i] {
                if per_run_dirty[j].contains(p) {
                    overlaps.insert(p.clone());
                }
                if let Some(ref decl_j) = per_run_declared[j]
                    && decl_j.iter().any(|pat| glob_matches(pat, p))
                {
                    overlaps.insert(p.clone());
                }
            }
            for p in &per_run_dirty[j] {
                if let Some(ref decl_i) = per_run_declared[i]
                    && decl_i.iter().any(|pat| glob_matches(pat, p))
                {
                    overlaps.insert(p.clone());
                }
            }
            if overlaps.is_empty()
                && let (Some(decl_i), Some(decl_j)) = (&per_run_declared[i], &per_run_declared[j])
            {
                for pat_a in decl_i {
                    for pat_b in decl_j {
                        if overlaps_normalized(pat_a, pat_b, tracked_files) {
                            overlaps.insert(format!("{pat_a} <-> {pat_b}"));
                        }
                    }
                }
            }
            if !overlaps.is_empty() {
                let pair = if runs[i].run_id <= runs[j].run_id {
                    (runs[i].run_id.clone(), runs[j].run_id.clone())
                } else {
                    (runs[j].run_id.clone(), runs[i].run_id.clone())
                };
                conflict_map.entry(pair).or_default().extend(overlaps);
            }
        }
    }

    let conflicts = conflict_map
        .into_iter()
        .map(|((run_a, run_b), paths)| RuntimeConflict {
            run_a,
            run_b,
            overlapping_paths: paths.into_iter().collect(),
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
    use std::fs;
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
        let out = Command::new("git")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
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
    fn normalization_rejects_escapes_nul_empty_and_broad_wildcards() {
        assert_eq!(
            normalize_scope_pattern(""),
            Err(ScopeRejectReason::EmptyPattern)
        );
        assert_eq!(
            normalize_scope_pattern("   "),
            Err(ScopeRejectReason::EmptyPattern)
        );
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
    }

    #[test]
    fn protected_paths_are_hard_blocked_including_subpaths_and_wildcards() {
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
        ] {
            let err = validate_scope_pattern(bad, &frozen, &tracked)
                .expect_err(&format!("expected protected rejection for {bad}"));
            assert!(
                matches!(err, ScopeRejectReason::ProtectedPath { .. }),
                "expected ProtectedPath for {bad}, got {err:?}"
            );
        }

        assert!(validate_scope_pattern("crates/a/**", &frozen, &tracked).is_ok());
    }

    #[test]
    fn frozen_paths_block_overlapping_scopes_without_false_positive_on_disjoint_files() {
        let frozen: Vec<String> = DEFAULT_FROZEN_PATHS
            .iter()
            .map(|s| (*s).to_string())
            .chain(std::iter::once("*.lock".to_string()))
            .collect();
        let tracked = vec![
            "Cargo.lock".to_string(),
            "design/SPEC/CONTRACTS.md".to_string(),
            "server-rs/crates/af-desk-db/migrations/001_init.sql".to_string(),
            "crates/a/src/lib.rs".to_string(),
        ];

        assert!(matches!(
            validate_scope_pattern("Cargo.lock", &frozen, &tracked),
            Err(ScopeRejectReason::FrozenPath { .. })
        ));
        assert!(matches!(
            validate_scope_pattern("design/SPEC/**", &frozen, &tracked),
            Err(ScopeRejectReason::FrozenPath { .. })
        ));
        assert!(matches!(
            validate_scope_pattern(
                "server-rs/crates/af-desk-db/migrations/002_new.sql",
                &frozen,
                &tracked
            ),
            Err(ScopeRejectReason::FrozenPath { .. })
        ));

        assert!(validate_scope_pattern("crates/a/src/lib.rs", &frozen, &tracked).is_ok());
        assert!(validate_scope_pattern("crates/a/**", &frozen, &tracked).is_ok());
    }

    #[test]
    fn overlaps_on_tracked_tree_detects_wildcard_and_prefix_intersections() {
        let tracked = vec![
            "crates/a/src/lib.rs".to_string(),
            "crates/b/src/lib.rs".to_string(),
            "foo/a.rs".to_string(),
        ];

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
        assert!(!overlaps_on_tracked_tree("*.lock", "crates/a/**", &tracked));
        assert!(overlaps_on_tracked_tree(
            "**/*.lock",
            "crates/a/**",
            &tracked
        ));
    }

    #[test]
    fn sterile_git_detects_committed_and_uncommitted_conflict_and_mutation_fails_without_uncommitted()
     {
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

        let frozen = vec!["Cargo.lock".to_string()];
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
    fn sterile_git_records_both_paths_on_staged_rename() {
        let repo = TempGitRepo::init("af-swarm-scope-rename");
        let wt = repo.add_worktree("wt-rename");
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
        let frozen = vec!["Cargo.lock".to_string()];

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
            Err(ScopeRejectReason::OverlapsActiveLease {
                ref lease_id,
                ..
            }) if lease_id == "orphan-run-1"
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
}
