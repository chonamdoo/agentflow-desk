use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::git_io::{resolve_commit_sha, run_git};

pub const ATTRIBUTE_SCHEMA: &str = "af-review-gate.attribute.v2";
pub const UNSHIP_TRIGGER: &str = "Remove Class B SZZ attribution helper once af-core ledger records controller-computed attribution directly on run.done events (#691)";
pub const DEFAULT_MAX_COMMITS: usize = 200;
pub const DEFAULT_WINDOW_DAYS: u64 = 14;
pub const DEFAULT_NULL_WINDOW_DAYS: u64 = 7;
pub const DEFAULT_NULL_TRIALS: usize = 100;
pub const SMALL_COMMIT_LOC_THRESHOLD: u64 = 949;

pub fn is_class_b_disabled_from_env() -> bool {
    env::var("AFDESK_B_OFF").ok().as_deref() == Some("1")
        || env::var("AF_B_OFF").ok().as_deref() == Some("1")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeOptions {
    pub head_ref: String,
    pub max_commits: usize,
    pub window_days: u64,
    pub null_window_days: u64,
    pub null_trials: usize,
    pub seed: u64,
    pub class_b_disabled: bool,
}

impl Default for AttributeOptions {
    fn default() -> Self {
        Self {
            head_ref: "HEAD".to_string(),
            max_commits: DEFAULT_MAX_COMMITS,
            window_days: DEFAULT_WINDOW_DAYS,
            null_window_days: DEFAULT_NULL_WINDOW_DAYS,
            null_trials: DEFAULT_NULL_TRIALS,
            seed: 691,
            class_b_disabled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributedCommit {
    pub sha: String,
    pub timestamp: i64,
    pub subject: String,
    pub is_merge: bool,
    pub loc_added: u64,
    pub loc_deleted: u64,
    pub size_stratum: String,
    pub title_fix: bool,
    pub inner_merge_fix: bool,
    pub followup_fix_within_window_title: bool,
    pub followup_fix_within_window_upper_bound: bool,
    pub followup_fix_within_null_window_upper_bound: bool,
    pub attributed_fix_count_title: usize,
    pub attributed_fix_count_upper_bound: usize,
    pub min_fix_lag_days: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributionPair {
    pub fix_sha: String,
    pub source_fix_sha: String,
    pub origin_sha: String,
    pub via_inner_merge: bool,
    pub lag_days: f64,
    pub within_window: bool,
    pub within_null_window: bool,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StratumSummary {
    pub total_logic_commits: usize,
    pub title_attributed_commits: usize,
    pub title_attributed_rate: f64,
    pub upper_bound_attributed_commits: usize,
    pub upper_bound_attributed_rate: f64,
    pub upper_bound_null_window_attributed_commits: usize,
    pub upper_bound_null_window_rate: f64,
    pub null_expected_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeSummary {
    pub total_commits: usize,
    pub logic_commits: usize,
    pub title_fix_commits: usize,
    pub inner_merge_fix_commits: usize,
    pub title_pair_count: usize,
    pub upper_bound_pair_count: usize,
    pub title_attributed_commits: usize,
    pub upper_bound_attributed_commits: usize,
    pub upper_bound_null_window_attributed_commits: usize,
    pub null_sampled_pair_count: usize,
    pub p50_lag_days: Option<f64>,
    pub p90_lag_days: Option<f64>,
    pub within_7d_ratio: f64,
    pub null_expected_attributed_commits: f64,
    pub small_stratum: StratumSummary,
    pub large_stratum: StratumSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeReport {
    pub schema: String,
    pub head_sha: String,
    pub disabled: bool,
    pub window_days: u64,
    pub null_window_days: u64,
    pub seed: u64,
    pub skipped_errors: Vec<String>,
    pub commits: Vec<AttributedCommit>,
    pub pairs: Vec<AttributionPair>,
    pub summary: AttributeSummary,
}

struct RawCommit {
    sha: String,
    timestamp: i64,
    parents: Vec<String>,
    subject: String,
}

pub fn is_excluded_path(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    let excluded_ext = [".md", ".json", ".yaml", ".yml", ".toml", ".lock", ".txt"];
    if excluded_ext.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.ends_with("_test.rs")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
}

pub fn is_fix_subject(subject: &str) -> bool {
    let trimmed = subject.trim().to_ascii_lowercase();
    if trimmed.starts_with("fix:")
        || trimmed.starts_with("fix(")
        || trimmed.starts_with("fix ")
        || trimmed.starts_with("hotfix")
        || trimmed.starts_with("revert")
    {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("merge pull request #") {
        return rest.contains("/fix/") || rest.contains("/fix-") || rest.contains("fix(");
    }
    false
}

pub fn attribute_repo(
    repo_root: &Path,
    opts: &AttributeOptions,
) -> Result<AttributeReport, String> {
    let head_sha = resolve_commit_sha(repo_root, &opts.head_ref)?;
    if opts.class_b_disabled {
        return Ok(AttributeReport {
            schema: ATTRIBUTE_SCHEMA.to_string(),
            head_sha,
            disabled: true,
            window_days: opts.window_days,
            null_window_days: opts.null_window_days,
            seed: opts.seed,
            skipped_errors: Vec::new(),
            commits: Vec::new(),
            pairs: Vec::new(),
            summary: empty_summary(),
        });
    }

    let max_arg = opts.max_commits.max(1).to_string();
    let log_out = run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "log",
            "--first-parent",
            "-n",
            &max_arg,
            "--format=%H%x1f%ct%x1f%P%x1f%s",
            &head_sha,
        ],
    )?;

    let mut raw_commits = Vec::new();
    for line in log_out.lines().filter(|l| !l.trim().is_empty()) {
        let mut parts = line.splitn(4, '\x1f');
        let sha = parts.next().unwrap_or_default().trim().to_string();
        let ts = parts
            .next()
            .unwrap_or_default()
            .trim()
            .parse::<i64>()
            .unwrap_or(0);
        let parents = parts
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let subject = parts.next().unwrap_or_default().to_string();
        if !sha.is_empty() {
            raw_commits.push(RawCommit {
                sha,
                timestamp: ts,
                parents,
                subject,
            });
        }
    }

    let mut fp_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut inner_to_fp: BTreeMap<String, String> = BTreeMap::new();
    let mut inner_fixes_by_fp: Vec<Vec<(String, String)>> = vec![Vec::new(); raw_commits.len()];
    let mut skipped_errors: Vec<String> = Vec::new();
    let mut commits: Vec<AttributedCommit> = Vec::with_capacity(raw_commits.len());

    for (idx, raw) in raw_commits.iter().enumerate() {
        fp_index.insert(raw.sha.clone(), idx);
        let is_merge = raw.parents.len() >= 2;
        let (loc_added, loc_deleted) = commit_logic_loc(repo_root, raw)?;
        let title_fix = is_fix_subject(&raw.subject);
        let mut inner_merge_fix = false;
        if is_merge {
            let mut seen_inner = BTreeSet::new();
            for other_parent in &raw.parents[1..] {
                let range = format!("{}..{}", raw.parents[0], other_parent);
                match run_git(
                    repo_root,
                    &[
                        "-c",
                        "core.quotepath=false",
                        "rev-list",
                        "--no-merges",
                        "--format=%H%x1f%P%x1f%s",
                        &range,
                    ],
                ) {
                    Ok(inner_out) => {
                        for line in inner_out.lines() {
                            if line.starts_with("commit ") || line.trim().is_empty() {
                                continue;
                            }
                            let mut parts = line.splitn(3, '\x1f');
                            let inner_sha = parts.next().unwrap_or_default().trim();
                            let inner_parents = parts.next().unwrap_or_default().trim();
                            let inner_sub = parts.next().unwrap_or_default();
                            if inner_sha.is_empty() || !seen_inner.insert(inner_sha.to_string()) {
                                continue;
                            }
                            inner_to_fp.insert(inner_sha.to_string(), raw.sha.clone());
                            if is_fix_subject(inner_sub) {
                                inner_merge_fix = true;
                                if let Some(p1) = inner_parents.split_whitespace().next() {
                                    inner_fixes_by_fp[idx]
                                        .push((p1.to_string(), inner_sha.to_string()));
                                }
                            }
                        }
                    }
                    Err(err) => {
                        skipped_errors.push(format!("rev-list {range}: {err}"));
                    }
                }
            }
        }
        let size_stratum = if loc_added <= SMALL_COMMIT_LOC_THRESHOLD {
            "small"
        } else {
            "large"
        };
        commits.push(AttributedCommit {
            sha: raw.sha.clone(),
            timestamp: raw.timestamp,
            subject: raw.subject.clone(),
            is_merge,
            loc_added,
            loc_deleted,
            size_stratum: size_stratum.to_string(),
            title_fix,
            inner_merge_fix,
            followup_fix_within_window_title: false,
            followup_fix_within_window_upper_bound: false,
            followup_fix_within_null_window_upper_bound: false,
            attributed_fix_count_title: 0,
            attributed_fix_count_upper_bound: 0,
            min_fix_lag_days: None,
        });
    }

    let mut pairs: Vec<AttributionPair> = Vec::new();
    let window_secs = (opts.window_days as f64) * 86_400.0;
    let null_window_secs = (opts.null_window_days as f64) * 86_400.0;

    for (idx, raw) in raw_commits.iter().enumerate() {
        let mut diff_targets: Vec<(String, String, bool)> = Vec::new();
        if commits[idx].title_fix {
            if let Some(p1) = raw.parents.first() {
                diff_targets.push((p1.clone(), raw.sha.clone(), false));
            }
        } else if commits[idx].inner_merge_fix {
            for (inner_p1, inner_sha) in &inner_fixes_by_fp[idx] {
                diff_targets.push((inner_p1.clone(), inner_sha.clone(), true));
            }
        } else {
            continue;
        }

        let mut merged_by_origin: BTreeMap<(String, String, bool), BTreeSet<String>> =
            BTreeMap::new();

        for (blame_base, source_fix_sha, via_inner_merge) in diff_targets {
            let deleted_ranges = match diff_deleted_ranges(repo_root, &blame_base, &source_fix_sha)
            {
                Ok(r) => r,
                Err(err) => {
                    skipped_errors.push(format!("diff {blame_base}..{source_fix_sha}: {err}"));
                    continue;
                }
            };
            for (file, ranges) in deleted_ranges {
                if is_excluded_path(&file) || ranges.is_empty() {
                    continue;
                }
                let mut blame_args: Vec<String> = vec![
                    "-c".to_string(),
                    "core.quotepath=false".to_string(),
                    "-c".to_string(),
                    "blame.ignoreRevsFile=".to_string(),
                    "blame".to_string(),
                    "--porcelain".to_string(),
                ];
                for (start, count) in ranges {
                    let end = start + count.saturating_sub(1);
                    blame_args.push("-L".to_string());
                    blame_args.push(format!("{start},{end}"));
                }
                blame_args.push(blame_base.clone());
                blame_args.push("--".to_string());
                blame_args.push(file.clone());
                let arg_refs: Vec<&str> = blame_args.iter().map(String::as_str).collect();
                let blame_out = match run_git(repo_root, &arg_refs) {
                    Ok(out) => out,
                    Err(err) => {
                        skipped_errors.push(format!("blame {blame_base}:{file}: {err}"));
                        continue;
                    }
                };
                for blamed_sha in parse_porcelain_shas(&blame_out) {
                    let mapped = if fp_index.contains_key(&blamed_sha) {
                        blamed_sha
                    } else if let Some(fp) = inner_to_fp.get(&blamed_sha) {
                        fp.clone()
                    } else {
                        continue;
                    };
                    if mapped == raw.sha {
                        continue;
                    }
                    merged_by_origin
                        .entry((mapped, source_fix_sha.clone(), via_inner_merge))
                        .or_default()
                        .insert(file.clone());
                }
            }
        }

        let mut seen_origins_for_fix = BTreeSet::new();
        for ((origin_sha, source_fix_sha, via_inner_merge), files) in merged_by_origin {
            let Some(&origin_idx) = fp_index.get(&origin_sha) else {
                continue;
            };
            let delta_secs = (raw.timestamp - commits[origin_idx].timestamp).max(0) as f64;
            let lag_days = delta_secs / 86_400.0;
            let within_window = delta_secs <= window_secs;
            let within_null_window = delta_secs <= null_window_secs;
            if within_window {
                commits[origin_idx].followup_fix_within_window_upper_bound = true;
                if !via_inner_merge {
                    commits[origin_idx].followup_fix_within_window_title = true;
                }
            }
            if within_null_window {
                commits[origin_idx].followup_fix_within_null_window_upper_bound = true;
            }
            if seen_origins_for_fix.insert(origin_sha.clone()) {
                commits[origin_idx].attributed_fix_count_upper_bound += 1;
                if !via_inner_merge {
                    commits[origin_idx].attributed_fix_count_title += 1;
                }
            }
            commits[origin_idx].min_fix_lag_days = Some(
                commits[origin_idx]
                    .min_fix_lag_days
                    .map_or(lag_days, |prev| prev.min(lag_days)),
            );
            pairs.push(AttributionPair {
                fix_sha: raw.sha.clone(),
                source_fix_sha,
                origin_sha,
                via_inner_merge,
                lag_days,
                within_window,
                within_null_window,
                files: files.into_iter().collect(),
            });
        }
    }

    let summary = build_summary(&commits, &pairs, &fp_index, opts);
    Ok(AttributeReport {
        schema: ATTRIBUTE_SCHEMA.to_string(),
        head_sha,
        disabled: false,
        window_days: opts.window_days,
        null_window_days: opts.null_window_days,
        seed: opts.seed,
        skipped_errors,
        commits,
        pairs,
        summary,
    })
}

fn commit_logic_loc(repo_root: &Path, raw: &RawCommit) -> Result<(u64, u64), String> {
    let out = if let Some(p1) = raw.parents.first() {
        run_git(
            repo_root,
            &[
                "-c",
                "core.quotepath=false",
                "diff",
                "--numstat",
                "--no-renames",
                "--no-ext-diff",
                "--no-color",
                "--no-textconv",
                "-z",
                p1,
                &raw.sha,
            ],
        )?
    } else {
        run_git(
            repo_root,
            &[
                "-c",
                "core.quotepath=false",
                "show",
                "--numstat",
                "--no-renames",
                "--no-ext-diff",
                "--no-color",
                "--no-textconv",
                "-z",
                "--format=",
                &raw.sha,
            ],
        )?
    };
    let mut added = 0u64;
    let mut deleted = 0u64;
    for rec in out.split('\0').filter(|r| !r.is_empty()) {
        let mut parts = rec.splitn(3, '\t');
        let Some(a_str) = parts.next() else {
            continue;
        };
        let Some(d_str) = parts.next() else {
            continue;
        };
        let Some(path) = parts.next() else {
            continue;
        };
        if is_excluded_path(path) {
            continue;
        }
        added += a_str.parse::<u64>().unwrap_or(0);
        deleted += d_str.parse::<u64>().unwrap_or(0);
    }
    Ok((added, deleted))
}

fn diff_deleted_ranges(
    repo_root: &Path,
    parent_sha: &str,
    commit_sha: &str,
) -> Result<BTreeMap<String, Vec<(u64, u64)>>, String> {
    let diff = run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "--unified=0",
            "--no-renames",
            "--no-ext-diff",
            "--no-color",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            parent_sha,
            commit_sha,
        ],
    )?;
    Ok(parse_unified_zero_deleted_ranges(&diff))
}

pub fn parse_unified_zero_deleted_ranges(diff: &str) -> BTreeMap<String, Vec<(u64, u64)>> {
    let mut out: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
    let mut current_file: Option<String> = None;
    let mut in_header = false;
    let mut remaining_old = 0u64;
    let mut remaining_new = 0u64;

    for line in diff.lines() {
        if remaining_old > 0 || remaining_new > 0 {
            if line.starts_with('-') {
                remaining_old = remaining_old.saturating_sub(1);
                continue;
            }
            if line.starts_with('+') {
                remaining_new = remaining_new.saturating_sub(1);
                continue;
            }
            if line.starts_with('\\') {
                continue;
            }
            remaining_old = 0;
            remaining_new = 0;
        }

        if line.starts_with("diff --git ") {
            current_file = None;
            in_header = true;
            continue;
        }
        if in_header {
            if line == "--- /dev/null" {
                current_file = None;
                continue;
            }
            if let Some(rest) = line.strip_prefix("--- a/") {
                let cleaned = rest.strip_suffix('\t').unwrap_or(rest);
                current_file = Some(cleaned.to_string());
                continue;
            }
            if line.starts_with("+++ ") {
                in_header = false;
                continue;
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("@@ -")
            && let Some(file) = current_file.as_ref()
        {
            let mut tokens = rest.split_whitespace();
            let Some(old_spec) = tokens.next() else {
                continue;
            };
            let new_spec = tokens.next().unwrap_or("+0,0").trim_start_matches('+');
            let (old_start, old_count) = parse_hunk_range(old_spec);
            let (_, new_count) = parse_hunk_range(new_spec);
            remaining_old = old_count;
            remaining_new = new_count;
            if old_start > 0 && old_count > 0 {
                out.entry(file.clone())
                    .or_default()
                    .push((old_start, old_count));
            }
        }
    }
    out
}

fn parse_hunk_range(spec: &str) -> (u64, u64) {
    let mut parts = spec.split(',');
    let start = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let count = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1);
    (start, count)
}

fn parse_porcelain_shas(blame_out: &str) -> BTreeSet<String> {
    let mut shas = BTreeSet::new();
    for line in blame_out.lines() {
        if line.starts_with('\t') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if first.len() == 40
            && first.bytes().all(|b| b.is_ascii_hexdigit())
            && parts.next().and_then(|s| s.parse::<u64>().ok()).is_some()
        {
            shas.insert(first.to_string());
        }
    }
    shas
}

fn build_summary(
    commits: &[AttributedCommit],
    pairs: &[AttributionPair],
    fp_index: &BTreeMap<String, usize>,
    opts: &AttributeOptions,
) -> AttributeSummary {
    let total_commits = commits.len();
    let logic_commits = commits.iter().filter(|c| c.loc_added > 0).count();
    let title_fix_commits = commits.iter().filter(|c| c.title_fix).count();
    let inner_merge_fix_commits = commits.iter().filter(|c| c.inner_merge_fix).count();
    let title_pair_count = pairs.iter().filter(|p| !p.via_inner_merge).count();
    let upper_bound_pair_count = pairs.len();
    let title_attributed_commits = commits
        .iter()
        .filter(|c| c.followup_fix_within_window_title)
        .count();
    let upper_bound_attributed_commits = commits
        .iter()
        .filter(|c| c.followup_fix_within_window_upper_bound)
        .count();
    let upper_bound_null_window_attributed_commits = commits
        .iter()
        .filter(|c| c.followup_fix_within_null_window_upper_bound)
        .count();

    let mut lags: Vec<f64> = pairs.iter().map(|p| p.lag_days).collect();
    lags.sort_by(|a, b| a.total_cmp(b));
    let p50_lag_days = percentile(&lags, 0.50);
    let p90_lag_days = percentile(&lags, 0.90);
    let within_7d_ratio = if pairs.is_empty() {
        0.0
    } else {
        pairs.iter().filter(|p| p.lag_days <= 7.0).count() as f64 / pairs.len() as f64
    };

    let (null_sampled_pair_count, null_total, null_small_rate, null_large_rate) =
        simulate_null_baseline(commits, pairs, fp_index, opts);

    let small_stratum = build_stratum(commits, "small", null_small_rate);
    let large_stratum = build_stratum(commits, "large", null_large_rate);

    AttributeSummary {
        total_commits,
        logic_commits,
        title_fix_commits,
        inner_merge_fix_commits,
        title_pair_count,
        upper_bound_pair_count,
        title_attributed_commits,
        upper_bound_attributed_commits,
        upper_bound_null_window_attributed_commits,
        null_sampled_pair_count,
        p50_lag_days,
        p90_lag_days,
        within_7d_ratio,
        null_expected_attributed_commits: null_total,
        small_stratum,
        large_stratum,
    }
}

fn build_stratum(
    commits: &[AttributedCommit],
    stratum: &str,
    null_expected_rate: f64,
) -> StratumSummary {
    let slice: Vec<&AttributedCommit> = commits
        .iter()
        .filter(|c| c.loc_added > 0 && c.size_stratum == stratum)
        .collect();
    let total_logic_commits = slice.len();
    let title_attributed_commits = slice
        .iter()
        .filter(|c| c.followup_fix_within_window_title)
        .count();
    let upper_bound_attributed_commits = slice
        .iter()
        .filter(|c| c.followup_fix_within_window_upper_bound)
        .count();
    let upper_bound_null_window_attributed_commits = slice
        .iter()
        .filter(|c| c.followup_fix_within_null_window_upper_bound)
        .count();
    let denom = total_logic_commits as f64;
    let rate = |n: usize| {
        if total_logic_commits == 0 {
            0.0
        } else {
            n as f64 / denom
        }
    };
    StratumSummary {
        total_logic_commits,
        title_attributed_commits,
        title_attributed_rate: rate(title_attributed_commits),
        upper_bound_attributed_commits,
        upper_bound_attributed_rate: rate(upper_bound_attributed_commits),
        upper_bound_null_window_attributed_commits,
        upper_bound_null_window_rate: rate(upper_bound_null_window_attributed_commits),
        null_expected_rate,
    }
}

fn simulate_null_baseline(
    commits: &[AttributedCommit],
    pairs: &[AttributionPair],
    fp_index: &BTreeMap<String, usize>,
    opts: &AttributeOptions,
) -> (usize, f64, f64, f64) {
    let trials = opts.null_trials.max(1);
    let null_window_secs = i64::try_from(opts.null_window_days)
        .unwrap_or(i64::MAX)
        .saturating_mul(86_400);
    let mut state = if opts.seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        opts.seed
    };

    let sampled_fix_indices: Vec<usize> = pairs
        .iter()
        .filter(|p| p.within_null_window)
        .filter_map(|p| fp_index.get(&p.fix_sha).copied())
        .collect();

    if sampled_fix_indices.is_empty() || commits.is_empty() {
        return (0, 0.0, 0.0, 0.0);
    }

    let small_total = commits
        .iter()
        .filter(|c| c.loc_added > 0 && c.size_stratum == "small")
        .count();
    let large_total = commits
        .iter()
        .filter(|c| c.loc_added > 0 && c.size_stratum == "large")
        .count();
    let mut sum_hits = 0usize;
    let mut sum_small_hits = 0usize;
    let mut sum_large_hits = 0usize;

    for _ in 0..trials {
        let mut hit_set = vec![false; commits.len()];
        for &fix_idx in &sampled_fix_indices {
            let fix_ts = commits[fix_idx].timestamp;
            let mut candidates: Vec<(usize, u64)> = Vec::new();
            let mut total_weight = 0u64;
            for (cand_idx, cand) in commits.iter().enumerate() {
                if cand_idx <= fix_idx || cand.loc_added == 0 {
                    continue;
                }
                let delta = fix_ts.saturating_sub(cand.timestamp);
                if delta >= 0 && delta <= null_window_secs {
                    total_weight = total_weight.saturating_add(cand.loc_added);
                    candidates.push((cand_idx, cand.loc_added));
                }
            }
            if total_weight == 0 {
                continue;
            }
            let mut pick = xorshift64(&mut state) % total_weight;
            for (cand_idx, w) in candidates {
                if pick < w {
                    hit_set[cand_idx] = true;
                    break;
                }
                pick -= w;
            }
        }
        for (idx, hit) in hit_set.iter().enumerate() {
            if *hit {
                sum_hits += 1;
                if commits[idx].size_stratum == "small" {
                    sum_small_hits += 1;
                } else {
                    sum_large_hits += 1;
                }
            }
        }
    }

    let t = trials as f64;
    let mean_total = sum_hits as f64 / t;
    let small_rate = if small_total == 0 {
        0.0
    } else {
        (sum_small_hits as f64 / t) / small_total as f64
    };
    let large_rate = if large_total == 0 {
        0.0
    } else {
        (sum_large_hits as f64 / t) / large_total as f64
    };
    (
        sampled_fix_indices.len(),
        mean_total,
        small_rate,
        large_rate,
    )
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn percentile(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
    Some(sorted[idx.min(sorted.len() - 1)])
}

fn empty_summary() -> AttributeSummary {
    AttributeSummary {
        total_commits: 0,
        logic_commits: 0,
        title_fix_commits: 0,
        inner_merge_fix_commits: 0,
        title_pair_count: 0,
        upper_bound_pair_count: 0,
        title_attributed_commits: 0,
        upper_bound_attributed_commits: 0,
        upper_bound_null_window_attributed_commits: 0,
        null_sampled_pair_count: 0,
        p50_lag_days: None,
        p90_lag_days: None,
        within_7d_ratio: 0.0,
        null_expected_attributed_commits: 0.0,
        small_stratum: StratumSummary {
            total_logic_commits: 0,
            title_attributed_commits: 0,
            title_attributed_rate: 0.0,
            upper_bound_attributed_commits: 0,
            upper_bound_attributed_rate: 0.0,
            upper_bound_null_window_attributed_commits: 0,
            upper_bound_null_window_rate: 0.0,
            null_expected_rate: 0.0,
        },
        large_stratum: StratumSummary {
            total_logic_commits: 0,
            title_attributed_commits: 0,
            title_attributed_rate: 0.0,
            upper_bound_attributed_commits: 0,
            upper_bound_attributed_rate: 0.0,
            upper_bound_null_window_attributed_commits: 0,
            upper_bound_null_window_rate: 0.0,
            null_expected_rate: 0.0,
        },
    }
}
