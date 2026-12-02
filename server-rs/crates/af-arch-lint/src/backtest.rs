use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use af_adr_lint::diff::parse_unified_diff;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::glob::normalize_posix_path;
use crate::schema::{
    ArchRulesConfig, BACKTEST_SCHEMA_VERSION, RuleConfig, RuleFixtures, RuleKind, RuleMode,
};
use crate::toml_io::quote_toml_str;
use crate::universal::evaluate_universal_rule_on_diff;

pub const DEFAULT_BACKTEST_COMMITS: usize = 100;
pub const MAX_BACKTEST_COMMITS: usize = 500;
pub const DEFAULT_MAX_TOTAL_DIFF_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_MAX_PER_COMMIT_DIFF_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_FP_RATIO_FOR_PROMOTION: f64 = 0.05;

#[derive(Debug, Clone)]
pub struct BacktestOptions {
    pub branch: Option<String>,
    pub max_commits: usize,
    pub max_total_diff_bytes: usize,
    pub max_per_commit_diff_bytes: usize,
    pub provenance: &'static str,
    pub dismissal_counts: BTreeMap<String, DismissalStats>,
}

impl Default for BacktestOptions {
    fn default() -> Self {
        Self {
            branch: None,
            max_commits: DEFAULT_BACKTEST_COMMITS,
            max_total_diff_bytes: DEFAULT_MAX_TOTAL_DIFF_BYTES,
            max_per_commit_diff_bytes: DEFAULT_MAX_PER_COMMIT_DIFF_BYTES,
            provenance: "git_history",
            dismissal_counts: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissalStats {
    pub dismissed: usize,
    pub total_samples: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleBacktestSummary {
    pub rule_id: String,
    pub kind: RuleKind,
    pub current_mode: RuleMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
    pub shadow_hits: usize,
    pub true_positive_hits: usize,
    pub estimated_false_positives: usize,
    pub fp_ratio: f64,
    pub dismissal_rate: Option<f64>,
    pub recommended_mode: RuleMode,
    pub firing_commits: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchRuleProposal {
    pub proposal_id: String,
    pub kind: String,
    pub rule_id: String,
    pub device_class: String,
    pub routing_target: String,
    pub apply_candidate: bool,
    pub status: String,
    pub max_allowed_stage: String,
    pub provenance: String,
    pub llm_calls_used: usize,
    pub recommended_mode: RuleMode,
    pub fp_ratio: f64,
    pub shadow_hits: usize,
    pub true_positive_hits: usize,
    pub estimated_false_positives: usize,
    pub target_path: String,
    pub cue: String,
    pub lesson: String,
    pub evidence: Vec<String>,
    pub remove_when: String,
    pub paired_fixtures: RuleFixtures,
    pub proposed_toml_patch: String,
    pub suggested_command: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacktestReport {
    pub schema_version: String,
    pub branch: String,
    pub commits_requested: usize,
    pub commits_analyzed: usize,
    pub max_total_diff_bytes: usize,
    pub max_per_commit_diff_bytes: usize,
    pub total_diff_bytes_scanned: usize,
    pub truncated: bool,
    pub llm_calls_used: usize,
    pub provenance: String,
    pub max_allowed_stage: String,
    pub g7_promotion_blocked: bool,
    pub rules: Vec<RuleBacktestSummary>,
    pub proposals: Vec<ArchRuleProposal>,
}

struct CommitRecord {
    subject: String,
    touched_files: BTreeSet<String>,
}

pub fn validate_git_branch_ref(branch: &str) -> Result<(), String> {
    if branch.is_empty() {
        return Err("branch ref must not be empty".to_string());
    }
    if branch.starts_with('-') {
        return Err(format!(
            "branch ref '{branch}' must not start with '-'"
        ));
    }
    if branch.contains("..") {
        return Err(format!("branch ref '{branch}' must not contain '..'"));
    }
    if branch
        .chars()
        .any(|c| c == '\0' || c.is_whitespace() || c.is_control())
    {
        return Err(format!(
            "branch ref '{branch}' contains forbidden whitespace or control characters"
        ));
    }
    Ok(())
}

pub fn run_backtest(
    repo_root: &Path,
    config: &ArchRulesConfig,
    options: &BacktestOptions,
) -> Result<BacktestReport, String> {
    let branch = options
        .branch
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string());
    validate_git_branch_ref(&branch)?;

    let resolved_sha = resolve_verified_commit_sha(repo_root, &branch)?;
    let max_commits = options.max_commits.clamp(1, MAX_BACKTEST_COMMITS);
    let max_total_diff_bytes = options.max_total_diff_bytes.max(1);
    let max_per_commit_diff_bytes = options.max_per_commit_diff_bytes.max(1);

    let commits = list_first_parent_commits(repo_root, &resolved_sha, max_commits)?;

    let mut records: Vec<CommitRecord> = Vec::with_capacity(commits.len());
    let mut rule_hits: BTreeMap<String, Vec<(usize, String, BTreeSet<String>)>> = BTreeMap::new();
    for rule in &config.rules {
        if rule.enabled {
            rule_hits.insert(rule.id.clone(), Vec::new());
        }
    }

    let mut total_diff_bytes_scanned = 0usize;
    let mut truncated = false;

    for (idx, (sha, subject)) in commits.iter().enumerate() {
        if total_diff_bytes_scanned >= max_total_diff_bytes {
            truncated = true;
            break;
        }
        let remaining_total = max_total_diff_bytes - total_diff_bytes_scanned;
        let per_commit_cap = max_per_commit_diff_bytes.min(remaining_total);
        let (diff_text, commit_truncated) =
            load_commit_diff_bounded(repo_root, sha, per_commit_cap)?;
        total_diff_bytes_scanned = total_diff_bytes_scanned.saturating_add(diff_text.len());
        if commit_truncated {
            truncated = true;
        }

        let file_diffs = parse_unified_diff(&diff_text);
        let touched: BTreeSet<String> = file_diffs
            .iter()
            .filter_map(|fd| fd.target_path().map(normalize_posix_path))
            .collect();

        for rule in &config.rules {
            if !rule.enabled || rule.kind.requires_adapter() {
                continue;
            }
            let hits = evaluate_universal_rule_on_diff(
                rule,
                &config.repo.exclude_globs,
                &file_diffs,
                &|fd| {
                    let s = fd.synthesize_content();
                    if s.is_empty() { None } else { Some(s) }
                },
            );
            if !hits.is_empty() {
                let hit_paths: BTreeSet<String> = hits.into_iter().map(|v| v.path).collect();
                rule_hits
                    .entry(rule.id.clone())
                    .or_default()
                    .push((idx, sha.clone(), hit_paths));
            }
        }

        records.push(CommitRecord {
            subject: subject.clone(),
            touched_files: touched,
        });
    }

    let mut rule_summaries = Vec::new();
    let mut proposals = Vec::new();

    for rule in &config.rules {
        if !rule.enabled {
            continue;
        }
        if rule.kind.requires_adapter() {
            rule_summaries.push(RuleBacktestSummary {
                rule_id: rule.id.clone(),
                kind: rule.kind,
                current_mode: rule.mode,
                skipped_reason: Some("adapter_rule_not_replayed".to_string()),
                shadow_hits: 0,
                true_positive_hits: 0,
                estimated_false_positives: 0,
                fp_ratio: 0.0,
                dismissal_rate: None,
                recommended_mode: rule.mode,
                firing_commits: Vec::new(),
            });
            continue;
        }

        let hits = rule_hits.get(&rule.id).cloned().unwrap_or_default();
        let shadow_hits = hits.len();
        let mut true_positive_hits = 0usize;
        let mut firing_commits = Vec::new();

        for (hit_idx, sha, hit_paths) in &hits {
            firing_commits.push(sha.clone());
            let followed_by_fix_or_revert = records[..*hit_idx].iter().any(|later| {
                is_fix_or_revert_subject(&later.subject)
                    && !later.touched_files.is_disjoint(hit_paths)
            });
            if followed_by_fix_or_revert || is_fix_or_revert_subject(&records[*hit_idx].subject) {
                true_positive_hits += 1;
            }
        }
        let estimated_false_positives = shadow_hits.saturating_sub(true_positive_hits);
        let fp_ratio = if shadow_hits == 0 {
            0.0
        } else {
            round4(estimated_false_positives as f64 / shadow_hits as f64)
        };

        let dismissal_stats = options.dismissal_counts.get(&rule.id);
        let dismissal_rate = dismissal_stats.and_then(|s| {
            if s.total_samples == 0 {
                None
            } else {
                Some(round4(s.dismissed as f64 / s.total_samples as f64))
            }
        });

        let recommended_mode = compute_recommended_mode(rule.mode, shadow_hits, fp_ratio);

        let should_subtract = dismissal_stats.is_some_and(|s| {
            s.total_samples >= rule.min_eval_samples
                && (s.dismissed as f64 / s.total_samples as f64) > rule.max_dismissal_rate
        }) || (rule.mode != RuleMode::Shadow
            && shadow_hits >= rule.min_eval_samples
            && fp_ratio > MAX_FP_RATIO_FOR_PROMOTION);

        if should_subtract {
            proposals.push(build_subtraction_proposal(
                rule,
                options.provenance,
                &ProposalMetrics {
                    shadow_hits,
                    true_positive_hits,
                    estimated_false_positives,
                    fp_ratio,
                    dismissal_rate,
                },
            ));
        } else if rule.mode == RuleMode::Shadow && shadow_hits > 0 {
            proposals.push(build_rule_proposal(
                rule,
                options.provenance,
                recommended_mode,
                &ProposalMetrics {
                    shadow_hits,
                    true_positive_hits,
                    estimated_false_positives,
                    fp_ratio,
                    dismissal_rate,
                },
                &firing_commits,
            ));
        }

        rule_summaries.push(RuleBacktestSummary {
            rule_id: rule.id.clone(),
            kind: rule.kind,
            current_mode: rule.mode,
            skipped_reason: None,
            shadow_hits,
            true_positive_hits,
            estimated_false_positives,
            fp_ratio,
            dismissal_rate,
            recommended_mode,
            firing_commits,
        });
    }

    rule_summaries.sort_by(|a, b| a.rule_id.cmp(&b.rule_id));
    proposals.sort_by(|a, b| a.proposal_id.cmp(&b.proposal_id));

    Ok(BacktestReport {
        schema_version: BACKTEST_SCHEMA_VERSION.to_string(),
        branch,
        commits_requested: max_commits,
        commits_analyzed: records.len(),
        max_total_diff_bytes,
        max_per_commit_diff_bytes,
        total_diff_bytes_scanned,
        truncated,
        llm_calls_used: 0,
        provenance: options.provenance.to_string(),
        max_allowed_stage: "proposed".to_string(),
        g7_promotion_blocked: true,
        rules: rule_summaries,
        proposals,
    })
}

pub fn compute_recommended_mode(current: RuleMode, shadow_hits: usize, fp_ratio: f64) -> RuleMode {
    if fp_ratio > MAX_FP_RATIO_FOR_PROMOTION {
        return RuleMode::Shadow;
    }
    if current == RuleMode::Shadow && shadow_hits > 0 {
        return RuleMode::RatchetDiff;
    }
    current
}

struct ProposalMetrics {
    shadow_hits: usize,
    true_positive_hits: usize,
    estimated_false_positives: usize,
    fp_ratio: f64,
    dismissal_rate: Option<f64>,
}

fn build_rule_proposal(
    rule: &RuleConfig,
    provenance: &'static str,
    recommended_mode: RuleMode,
    metrics: &ProposalMetrics,
    firing_commits: &[String],
) -> ArchRuleProposal {
    let id = deterministic_proposal_id("arch_rule_proposal", &rule.id, recommended_mode.as_str());
    let patch = format!(
        "[[rules]]\nid = {}\nmode = {}\n",
        quote_toml_str(&rule.id),
        quote_toml_str(recommended_mode.as_str())
    );
    let evidence = vec![
        format!("shadowHits={}", metrics.shadow_hits),
        format!("truePositiveHits={}", metrics.true_positive_hits),
        format!(
            "estimatedFalsePositives={}",
            metrics.estimated_false_positives
        ),
        format!("fpRatio={:.4}", metrics.fp_ratio),
        format!(
            "sampleCommits={}",
            firing_commits
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(",")
        ),
    ];
    let lesson = if metrics.fp_ratio > MAX_FP_RATIO_FOR_PROMOTION {
        format!(
            "Keep rule '{}' in shadow mode: fpRatio ({:.2}) exceeds 0.05 promotion threshold",
            rule.id, metrics.fp_ratio
        )
    } else {
        format!(
            "Candidate to promote rule '{}' from '{}' to '{}' after human review (fpRatio={:.4})",
            rule.id,
            rule.mode.as_str(),
            recommended_mode.as_str(),
            metrics.fp_ratio
        )
    };
    ArchRuleProposal {
        proposal_id: id,
        kind: "arch_rule_proposal".to_string(),
        rule_id: rule.id.clone(),
        device_class: "J".to_string(),
        routing_target: "text_proposal_only".to_string(),
        apply_candidate: false,
        status: "proposed".to_string(),
        max_allowed_stage: "proposed".to_string(),
        provenance: provenance.to_string(),
        llm_calls_used: 0,
        recommended_mode,
        fp_ratio: metrics.fp_ratio,
        shadow_hits: metrics.shadow_hits,
        true_positive_hits: metrics.true_positive_hits,
        estimated_false_positives: metrics.estimated_false_positives,
        target_path: ".agent-flow/arch-rules.toml".to_string(),
        cue: format!("Backtest hit on rule '{}'", rule.id),
        lesson,
        evidence,
        remove_when: if rule.remove_when.is_empty() {
            format!(
                "Dismissal rate exceeds {:.2} over {} samples or underlying failure class disappears",
                rule.max_dismissal_rate, rule.min_eval_samples
            )
        } else {
            rule.remove_when.clone()
        },
        paired_fixtures: rule.fixtures.clone(),
        proposed_toml_patch: patch,
        suggested_command: format!(
            "Review .agent-flow/arch-rules.toml and update rule '{}' mode to '{}' manually",
            rule.id,
            recommended_mode.as_str()
        ),
    }
}

fn build_subtraction_proposal(
    rule: &RuleConfig,
    provenance: &'static str,
    metrics: &ProposalMetrics,
) -> ArchRuleProposal {
    let id = deterministic_proposal_id("subtract_arch_rule", &rule.id, "shadow");
    let mut evidence = vec![
        format!("shadowHits={}", metrics.shadow_hits),
        format!("truePositiveHits={}", metrics.true_positive_hits),
        format!(
            "estimatedFalsePositives={}",
            metrics.estimated_false_positives
        ),
        format!("fpRatio={:.4}", metrics.fp_ratio),
    ];
    if let Some(rate) = metrics.dismissal_rate {
        evidence.push(format!("dismissalRate={rate:.4}"));
    }
    ArchRuleProposal {
        proposal_id: id,
        kind: "subtract_arch_rule".to_string(),
        rule_id: rule.id.clone(),
        device_class: "J".to_string(),
        routing_target: "text_proposal_only".to_string(),
        apply_candidate: false,
        status: "proposed".to_string(),
        max_allowed_stage: "proposed".to_string(),
        provenance: provenance.to_string(),
        llm_calls_used: 0,
        recommended_mode: RuleMode::Shadow,
        fp_ratio: metrics.fp_ratio,
        shadow_hits: metrics.shadow_hits,
        true_positive_hits: metrics.true_positive_hits,
        estimated_false_positives: metrics.estimated_false_positives,
        target_path: ".agent-flow/arch-rules.toml".to_string(),
        cue: format!("High noise or dismissal rate on rule '{}'", rule.id),
        lesson: format!(
            "Consider demoting or retiring rule '{}' due to excessive false positives or dismissals",
            rule.id
        ),
        evidence,
        remove_when: format!(
            "Applied once rule '{}' is refined or retired in .agent-flow/arch-rules.toml",
            rule.id
        ),
        paired_fixtures: rule.fixtures.clone(),
        proposed_toml_patch: format!(
            "[[rules]]\nid = {}\nmode = \"shadow\"\n",
            quote_toml_str(&rule.id)
        ),
        suggested_command: format!(
            "Review noise evidence and manually demote or remove rule '{}' in .agent-flow/arch-rules.toml",
            rule.id
        ),
    }
}

fn deterministic_proposal_id(kind: &str, rule_id: &str, target: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    hasher.update(rule_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(target.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("arch_{}", &digest[..16])
}

fn is_fix_or_revert_subject(subject: &str) -> bool {
    let lower = subject.trim().to_ascii_lowercase();
    lower.starts_with("revert")
        || lower.starts_with("fix:")
        || lower.starts_with("fix(")
        || lower.starts_with("hotfix")
        || lower.starts_with("bugfix")
        || lower.contains("revert \"")
}

fn resolve_verified_commit_sha(repo_root: &Path, branch: &str) -> Result<String, String> {
    let spec = format!("{branch}^{{commit}}");
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "rev-parse",
            "--verify",
            "--end-of-options",
            &spec,
        ])
        .output()
        .map_err(|e| format!("failed to run git rev-parse: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "invalid commit ref '{branch}': {}",
            stderr.trim()
        ));
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("unexpected resolved commit SHA '{sha}'"));
    }
    Ok(sha)
}

fn list_first_parent_commits(
    repo_root: &Path,
    verified_sha: &str,
    max_commits: usize,
) -> Result<Vec<(String, String)>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "rev-list",
            "--first-parent",
            "-n",
            &max_commits.to_string(),
            "--format=%H\t%s",
            "--end-of-options",
            verified_sha,
        ])
        .output()
        .map_err(|e| format!("failed to run git rev-list: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git rev-list failed: {}", stderr.trim()));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut commits = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("commit ") || line.trim().is_empty() {
            continue;
        }
        if let Some((sha, subject)) = line.split_once('\t') {
            commits.push((sha.trim().to_string(), subject.trim().to_string()));
        }
    }
    Ok(commits)
}

fn load_commit_diff_bounded(
    repo_root: &Path,
    sha: &str,
    max_bytes: usize,
) -> Result<(String, bool), String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "diff-tree",
            "--no-commit-id",
            "-p",
            "--root",
            "--unified=3",
            "--no-ext-diff",
            "--no-color",
            "--end-of-options",
            sha,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn git diff-tree for {sha}: {e}"))?;

    let mut buf = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let mut limited = stdout.take((max_bytes + 1) as u64);
        limited
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read git diff-tree output for {sha}: {e}"))?;
    }

    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
        let _ = child.kill();
        let _ = child.wait();
    } else {
        let status = child
            .wait()
            .map_err(|e| format!("failed waiting on git diff-tree for {sha}: {e}"))?;
        if !status.success() {
            let mut err_buf = Vec::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_end(&mut err_buf);
            }
            return Err(format!(
                "git diff-tree failed for {sha}: {}",
                String::from_utf8_lossy(&err_buf).trim()
            ));
        }
    }

    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}
