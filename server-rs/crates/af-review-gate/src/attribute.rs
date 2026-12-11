use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::git_io::{resolve_commit_sha, run_git};

pub const ATTRIBUTE_SCHEMA: &str = "af-review-gate.attribute.v1";
pub const UNSHIP_TRIGGER: &str = "Remove Class B SZZ attribution helper once af-core ledger records controller-computed attribution directly on run.done events (#691)";
pub const DEFAULT_MAX_COMMITS: usize = 200;
pub const DEFAULT_WINDOW_DAYS: u64 = 14;
pub const DEFAULT_NULL_WINDOW_DAYS: u64 = 7;
pub const DEFAULT_NULL_TRIALS: usize = 100;
pub const SMALL_COMMIT_LOC_THRESHOLD: u64 = 949;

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
    pub followup_fix_within_window: bool,
    pub attributed_fix_count: usize,
    pub min_fix_lag_days: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributionPair {
    pub fix_sha: String,
    pub origin_sha: String,
    pub via_inner_merge: bool,
    pub lag_days: f64,
    pub within_window: bool,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StratumSummary {
    pub total_commits: usize,
    pub attributed_commits: usize,
    pub attributed_rate: f64,
    pub null_expected_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttributeSummary {
    pub total_commits: usize,
    pub title_fix_commits: usize,
    pub inner_merge_fix_commits: usize,
    pub pair_count: usize,
    pub attributed_commits: usize,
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
    let mut commits: Vec<AttributedCommit> = Vec::with_capacity(raw_commits.len());

    for (idx, raw) in raw_commits.iter().enumerate() {
        fp_index.insert(raw.sha.clone(), idx);
        let is_merge = raw.parents.len() >= 2;
        let (loc_added, loc_deleted) = commit_logic_loc(repo_root, raw)?;
        let title_fix = is_fix_subject(&raw.subject);
        let mut inner_merge_fix = false;
        if is_merge {
            let range = format!("{}..{}", raw.parents[0], raw.parents[1]);
            if let Ok(inner_out) = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "rev-list",
                    "--no-merges",
                    "--format=%H%x1f%s",
                    &range,
                ],
            ) {
                for line in inner_out.lines() {
                    if line.starts_with("commit ") || line.trim().is_empty() {
                        continue;
                    }
                    let mut parts = line.splitn(2, '\x1f');
                    let inner_sha = parts.next().unwrap_or_default().trim();
                    let inner_sub = parts.next().unwrap_or_default();
                    if !inner_sha.is_empty() {
                        inner_to_fp.insert(inner_sha.to_string(), raw.sha.clone());
                        if is_fix_subject(inner_sub) {
                            inner_merge_fix = true;
                        }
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
            followup_fix_within_window: false,
            attributed_fix_count: 0,
            min_fix_lag_days: None,
        });
    }

    let mut pairs: Vec<AttributionPair> = Vec::new();
    let window_secs = (opts.window_days as f64) * 86_400.0;

    for (idx, raw) in raw_commits.iter().enumerate() {
        let is_fix = commits[idx].title_fix || commits[idx].inner_merge_fix;
        if !is_fix {
            continue;
        }
        let Some(p1) = raw.parents.first() else {
            continue;
        };
        let via_inner_merge = !commits[idx].title_fix && commits[idx].inner_merge_fix;
        let deleted_ranges = diff_deleted_ranges(repo_root, p1, &raw.sha)?;
        let mut blamed_by_origin: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (file, ranges) in deleted_ranges {
            if is_excluded_path(&file) {
                continue;
            }
            for (start, count) in ranges {
                let end = start + count.saturating_sub(1);
                let line_spec = format!("{start},{end}");
                let Ok(blame_out) = run_git(
                    repo_root,
                    &[
                        "-c",
                        "core.quotepath=false",
                        "blame",
                        "--porcelain",
                        "-L",
                        &line_spec,
                        p1,
                        "--",
                        &file,
                    ],
                ) else {
                    continue;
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
                    blamed_by_origin
                        .entry(mapped)
                        .or_default()
                        .insert(file.clone());
                }
            }
        }
        for (origin_sha, files) in blamed_by_origin {
            let Some(&origin_idx) = fp_index.get(&origin_sha) else {
                continue;
            };
            let delta_secs = (raw.timestamp - commits[origin_idx].timestamp).max(0) as f64;
            let lag_days = delta_secs / 86_400.0;
            let within_window = delta_secs <= window_secs;
            if within_window {
                commits[origin_idx].followup_fix_within_window = true;
            }
            commits[origin_idx].attributed_fix_count += 1;
            commits[origin_idx].min_fix_lag_days = Some(
                commits[origin_idx]
                    .min_fix_lag_days
                    .map_or(lag_days, |prev| prev.min(lag_days)),
            );
            pairs.push(AttributionPair {
                fix_sha: raw.sha.clone(),
                origin_sha,
                via_inner_merge,
                lag_days,
                within_window,
                files: files.into_iter().collect(),
            });
        }
    }

    let summary = build_summary(&commits, &pairs, opts);
    Ok(AttributeReport {
        schema: ATTRIBUTE_SCHEMA.to_string(),
        head_sha,
        disabled: false,
        window_days: opts.window_days,
        null_window_days: opts.null_window_days,
        seed: opts.seed,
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
                "--format=",
                &raw.sha,
            ],
        )?
    };
    let mut added = 0u64;
    let mut deleted = 0u64;
    for line in out.lines() {
        let mut parts = line.split('\t');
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
            parent_sha,
            commit_sha,
        ],
    )?;
    let mut out: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
    let mut current_file: Option<String> = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("--- a/") {
            current_file = Some(rest.to_string());
        } else if line.starts_with("--- /dev/null") {
            current_file = None;
        } else if let Some(rest) = line.strip_prefix("@@ -")
            && let Some(file) = current_file.as_ref()
            && let Some(old_spec) = rest.split_whitespace().next()
        {
            let mut spec_parts = old_spec.split(',');
            let start = spec_parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let count = spec_parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(1);
            if start > 0 && count > 0 {
                out.entry(file.clone()).or_default().push((start, count));
            }
        }
    }
    Ok(out)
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
    opts: &AttributeOptions,
) -> AttributeSummary {
    let total_commits = commits.len();
    let title_fix_commits = commits.iter().filter(|c| c.title_fix).count();
    let inner_merge_fix_commits = commits.iter().filter(|c| c.inner_merge_fix).count();
    let attributed_commits = commits
        .iter()
        .filter(|c| c.followup_fix_within_window)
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

    let (null_total, null_small_rate, null_large_rate) = simulate_null_baseline(commits, opts);

    let small_stratum = build_stratum(commits, "small", null_small_rate);
    let large_stratum = build_stratum(commits, "large", null_large_rate);

    AttributeSummary {
        total_commits,
        title_fix_commits,
        inner_merge_fix_commits,
        pair_count: pairs.len(),
        attributed_commits,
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
        .filter(|c| c.size_stratum == stratum)
        .collect();
    let total_commits = slice.len();
    let attributed_commits = slice
        .iter()
        .filter(|c| c.followup_fix_within_window)
        .count();
    let attributed_rate = if total_commits == 0 {
        0.0
    } else {
        attributed_commits as f64 / total_commits as f64
    };
    StratumSummary {
        total_commits,
        attributed_commits,
        attributed_rate,
        null_expected_rate,
    }
}

fn simulate_null_baseline(
    commits: &[AttributedCommit],
    opts: &AttributeOptions,
) -> (f64, f64, f64) {
    let trials = opts.null_trials.max(1);
    let null_window_secs = (opts.null_window_days as i64).saturating_mul(86_400);
    let mut state = if opts.seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        opts.seed
    };

    let fix_indices: Vec<usize> = commits
        .iter()
        .enumerate()
        .filter(|(_, c)| c.title_fix || c.inner_merge_fix)
        .map(|(i, _)| i)
        .collect();

    if fix_indices.is_empty() || commits.is_empty() {
        return (0.0, 0.0, 0.0);
    }

    let small_total = commits.iter().filter(|c| c.size_stratum == "small").count();
    let large_total = commits.iter().filter(|c| c.size_stratum == "large").count();
    let mut sum_hits = 0usize;
    let mut sum_small_hits = 0usize;
    let mut sum_large_hits = 0usize;

    for _ in 0..trials {
        let mut hit_set = vec![false; commits.len()];
        for &fix_idx in &fix_indices {
            let fix_ts = commits[fix_idx].timestamp;
            let mut candidates: Vec<(usize, u64)> = Vec::new();
            let mut total_weight = 0u64;
            for (cand_idx, cand) in commits.iter().enumerate() {
                if cand_idx <= fix_idx {
                    continue;
                }
                let delta = fix_ts - cand.timestamp;
                if delta >= 0 && delta <= null_window_secs {
                    let w = cand.loc_added.max(1);
                    total_weight = total_weight.saturating_add(w);
                    candidates.push((cand_idx, w));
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
    (mean_total, small_rate, large_rate)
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
        title_fix_commits: 0,
        inner_merge_fix_commits: 0,
        pair_count: 0,
        attributed_commits: 0,
        p50_lag_days: None,
        p90_lag_days: None,
        within_7d_ratio: 0.0,
        null_expected_attributed_commits: 0.0,
        small_stratum: StratumSummary {
            total_commits: 0,
            attributed_commits: 0,
            attributed_rate: 0.0,
            null_expected_rate: 0.0,
        },
        large_stratum: StratumSummary {
            total_commits: 0,
            attributed_commits: 0,
            attributed_rate: 0.0,
            null_expected_rate: 0.0,
        },
    }
}
