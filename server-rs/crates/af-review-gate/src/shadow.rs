use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::attribute::{
    AttributeOptions, AttributedCommit, DEFAULT_MAX_COMMITS, DEFAULT_WINDOW_DAYS, attribute_repo,
};
use crate::breaker::{BreakerEvent, BreakerThresholds, SizeStratum, snapshot_from_metrics_input};
use crate::eligibility::{
    EligibilityGuards, EligibilityInput, EligibilityReason, EligibilityReport, MergeEligibility,
    Principal, evaluate_eligibility,
};
use crate::git_io::{
    LoadedBasePolicy, load_blob_bytes_at_ref, load_git_diff_and_paths, load_policy_from_base_blob,
    resolve_commit_sha, run_git, validate_relative_policy_path,
};
use crate::judge::{CoverageOutcome, CoverageTerminal, GateDecision, GateReport};
use crate::manifest::{ManifestBuildInput, ReviewManifest, build_manifest};
use crate::metrics::{MetricsInput, UnitMetricsRecord};
use crate::policy::{DEFAULT_POLICY_REL_PATH, GateMode, GatePolicy, parse_policy_json};
use crate::sha256_hex;
use crate::submission::Verdict;
use crate::tier::{RiskTier, classify_tier_with_policy_sha};

pub const SHADOW_RECORD_SCHEMA: &str = "af-review-gate.shadow-record.v1";
pub const SHADOW_LINK_SCHEMA: &str = "af-review-gate.shadow-link.v1";
pub const SHADOW_UNSHIP_TRIGGER: &str = "Remove Class B shadow-record and shadow-link helpers once af-core ledger natively records shadow evaluations and controller-computed 14d follow-up fix attribution on run.done events (#691)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowEvalRecord {
    pub schema: String,
    pub unit_id: String,
    pub base_sha: String,
    pub head_sha: String,
    pub policy_sha256: String,
    pub mode: GateMode,
    pub tier: RiskTier,
    pub diff_loc: usize,
    pub size_stratum: String,
    pub eligibility: MergeEligibility,
    pub eligibility_reasons: Vec<EligibilityReason>,
    pub reviewers: Vec<String>,
    pub normalized_providers: Vec<String>,
    pub same_provider_duplicate: bool,
    pub recorded_at_epoch_sec: i64,
    pub merge_behavior_altered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowRecordResult {
    pub schema: String,
    pub disabled: bool,
    pub mode: Option<GateMode>,
    pub ledger_path: String,
    pub merge_behavior_altered: bool,
    pub record: Option<ShadowEvalRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowRecordOptions {
    pub repo_root: PathBuf,
    pub base_ref: String,
    pub head_ref: String,
    pub policy_path: Option<PathBuf>,
    pub ledger_path: PathBuf,
    pub reviewers: Vec<String>,
    pub unit_id: Option<String>,
    pub requested_by: Option<Principal>,
    pub class_b_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowLinkOptions {
    pub repo_root: PathBuf,
    pub ledger_path: PathBuf,
    pub out_units_path: PathBuf,
    pub base_ref: String,
    pub max_commits: usize,
    pub window_days: u64,
    pub class_b_disabled: bool,
}

impl Default for ShadowLinkOptions {
    fn default() -> Self {
        Self {
            repo_root: PathBuf::from("."),
            ledger_path: PathBuf::new(),
            out_units_path: PathBuf::new(),
            base_ref: "HEAD".to_string(),
            max_commits: DEFAULT_MAX_COMMITS,
            window_days: DEFAULT_WINDOW_DAYS,
            class_b_disabled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowLinkResult {
    pub schema: String,
    pub disabled: bool,
    pub head_sha: String,
    pub ledger_records: usize,
    pub linked_units: usize,
    pub followup_fix_true_count: usize,
    pub followup_fix_false_count: usize,
    pub out_units_path: String,
}

pub fn normalize_provider_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let prefix = trimmed.split([':', '/']).next().unwrap_or(trimmed).trim();
    prefix.to_ascii_lowercase()
}

pub fn parse_reviewers_csv(csv: &str) -> Vec<String> {
    csv.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn detect_same_provider_duplicate(reviewers: &[String]) -> (Vec<String>, bool) {
    let mut normalized = Vec::with_capacity(reviewers.len());
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for reviewer in reviewers {
        let provider = normalize_provider_name(reviewer);
        if provider.is_empty() {
            continue;
        }
        *counts.entry(provider.clone()).or_insert(0) += 1;
        normalized.push(provider);
    }
    let duplicate = counts.values().any(|&count| count >= 2);
    (normalized, duplicate)
}

pub fn compute_diff_loc(
    repo_root: &Path,
    base_sha: &str,
    head_sha: &str,
    policy: &GatePolicy,
) -> Result<usize, String> {
    let out = run_git(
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
            base_sha,
            head_sha,
            "--",
        ],
    )?;
    let mut total = 0usize;
    for rec in out.split('\0').filter(|entry| !entry.is_empty()) {
        let mut parts = rec.splitn(3, '\t');
        let Some(added_str) = parts.next() else {
            continue;
        };
        let Some(deleted_str) = parts.next() else {
            continue;
        };
        let Some(path) = parts.next() else {
            continue;
        };
        if policy.matching_exclude_glob(path).is_some() {
            continue;
        }
        let added = added_str.parse::<usize>().unwrap_or(0);
        let deleted = deleted_str.parse::<usize>().unwrap_or(0);
        total = total.saturating_add(added).saturating_add(deleted);
    }
    Ok(total)
}

pub fn load_policy_for_shadow(
    repo_root: &Path,
    base_sha: &str,
    policy_path: Option<&Path>,
) -> Result<LoadedBasePolicy, String> {
    let Some(path) = policy_path else {
        return load_policy_from_base_blob(repo_root, base_sha, DEFAULT_POLICY_REL_PATH);
    };
    if let Some(path_str) = path.to_str()
        && let Ok(rel) = validate_relative_policy_path(path_str)
        && load_blob_bytes_at_ref(repo_root, base_sha, &rel)?.is_some()
    {
        return load_policy_from_base_blob(repo_root, base_sha, &rel);
    }
    let disk_path = if path.is_file() {
        path.to_path_buf()
    } else if !path.is_absolute() && repo_root.join(path).is_file() {
        repo_root.join(path)
    } else {
        return Err(format!("policy file not found: {}", path.display()));
    };
    let raw = fs::read_to_string(&disk_path)
        .map_err(|err| format!("failed to read policy {}: {err}", disk_path.display()))?;
    let policy = parse_policy_json(&raw)?;
    let policy_sha256 = sha256_hex(raw.as_bytes());
    Ok(LoadedBasePolicy {
        policy,
        policy_sha256,
        from_base_blob: false,
    })
}

fn commit_timestamp_epoch_sec(repo_root: &Path, commit_sha: &str) -> i64 {
    run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "show",
            "-s",
            "--format=%ct",
            commit_sha,
        ],
    )
    .ok()
    .and_then(|out| out.trim().parse::<i64>().ok())
    .unwrap_or(0)
}

pub fn append_shadow_record(ledger_path: &Path, record: &ShadowEvalRecord) -> Result<(), String> {
    if let Some(parent) = ledger_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create ledger directory {}: {err}",
                parent.display()
            )
        })?;
    }
    let line = serde_json::to_string(record)
        .map_err(|err| format!("failed to serialize shadow record: {err}"))?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(ledger_path)
        .map_err(|err| format!("failed to open ledger {}: {err}", ledger_path.display()))?;
    writeln!(file, "{line}")
        .map_err(|err| format!("failed to append ledger {}: {err}", ledger_path.display()))?;
    Ok(())
}

pub fn append_shadow_record_from_eligibility(
    repo_root: &Path,
    manifest: &ReviewManifest,
    loaded_policy: &LoadedBasePolicy,
    eligibility_report: &EligibilityReport,
    reviewers: &[String],
    ledger_path: &Path,
) -> Result<ShadowEvalRecord, String> {
    let diff_loc = compute_diff_loc(
        repo_root,
        &manifest.base_sha,
        &manifest.head_sha,
        &loaded_policy.policy,
    )?;
    let size_stratum = SizeStratum::from_diff_loc(diff_loc).as_str().to_string();
    let (normalized_providers, same_provider_duplicate) = detect_same_provider_duplicate(reviewers);
    let recorded_at_epoch_sec = commit_timestamp_epoch_sec(repo_root, &manifest.head_sha);
    let record = ShadowEvalRecord {
        schema: SHADOW_RECORD_SCHEMA.to_string(),
        unit_id: manifest.head_sha.clone(),
        base_sha: manifest.base_sha.clone(),
        head_sha: manifest.head_sha.clone(),
        policy_sha256: loaded_policy.policy_sha256.clone(),
        mode: loaded_policy.policy.mode,
        tier: eligibility_report.tier,
        diff_loc,
        size_stratum,
        eligibility: eligibility_report.eligibility,
        eligibility_reasons: eligibility_report.reasons.clone(),
        reviewers: reviewers.to_vec(),
        normalized_providers,
        same_provider_duplicate,
        recorded_at_epoch_sec,
        merge_behavior_altered: false,
    };
    append_shadow_record(ledger_path, &record)?;
    Ok(record)
}

pub fn record_shadow_eval(opts: &ShadowRecordOptions) -> Result<ShadowRecordResult, String> {
    if opts.class_b_disabled {
        return Ok(ShadowRecordResult {
            schema: SHADOW_RECORD_SCHEMA.to_string(),
            disabled: true,
            mode: None,
            ledger_path: opts.ledger_path.display().to_string(),
            merge_behavior_altered: false,
            record: None,
        });
    }

    let base_sha = resolve_commit_sha(&opts.repo_root, &opts.base_ref)?;
    let head_sha = resolve_commit_sha(&opts.repo_root, &opts.head_ref)?;
    let loaded_policy =
        load_policy_for_shadow(&opts.repo_root, &base_sha, opts.policy_path.as_deref())?;
    let loaded_diff =
        load_git_diff_and_paths(&opts.repo_root, &base_sha, &base_sha, &head_sha, None)?;
    let manifest = build_manifest(&ManifestBuildInput {
        base_sha: &base_sha,
        head_sha: &head_sha,
        range_base_sha: &base_sha,
        round: 1,
        diff_text: &loaded_diff.diff_text,
        expected_paths: Some(&loaded_diff.expected_paths),
        diff_truncated: loaded_diff.truncated,
        policy: &loaded_policy.policy,
        policy_sha256: Some(&loaded_policy.policy_sha256),
    });
    let tier_outcome = classify_tier_with_policy_sha(
        &manifest,
        &loaded_policy.policy,
        &loaded_policy.policy_sha256,
    );
    let diff_loc = compute_diff_loc(&opts.repo_root, &base_sha, &head_sha, &loaded_policy.policy)?;
    let size_stratum = SizeStratum::from_diff_loc(diff_loc).as_str().to_string();

    let manifest_sha256 = manifest.canonical_sha256();
    let reviewable_count = manifest.reviewable_paths().len();
    let shadow_gate_report = GateReport {
        manifest_sha256: manifest_sha256.clone(),
        submission_sha256: sha256_hex(b"shadow-observation"),
        effective_verdict: Verdict::RequestChanges,
        coverage: CoverageOutcome {
            total: reviewable_count,
            reviewed: 0,
            skipped: 0,
            unmentioned: reviewable_count,
            excluded: manifest.items.len().saturating_sub(reviewable_count),
            unmentioned_paths: manifest
                .reviewable_paths()
                .into_iter()
                .map(ToString::to_string)
                .collect(),
            terminal: CoverageTerminal::Failed,
        },
        positions: Vec::new(),
        out_of_range_findings: Vec::new(),
        ungrounded_blocking_findings: Vec::new(),
        repeat_findings: Vec::new(),
        reopened_findings: Vec::new(),
        author_self_close_blocked: Vec::new(),
        findings: Vec::new(),
        decision: GateDecision::NeedsHuman,
        reasons: Vec::new(),
    };
    let requested_by = opts.requested_by.clone().unwrap_or(Principal::Agent {
        agent_id: "shadow-observer".to_string(),
    });
    let elig_input = EligibilityInput {
        manifest_sha256,
        manifest_policy_sha256: manifest.policy_sha256.clone(),
        manifest_head_sha: manifest.head_sha.clone(),
        current_head_sha: head_sha.clone(),
        tier_outcome: tier_outcome.clone(),
        requested_by,
        human_slot_evidence: None,
        gate_report: shadow_gate_report,
        breaker_open: true,
        breaker_causes: vec!["shadow: observation-only recording".to_string()],
        breaker_inputs_sha256: None,
        breaker_trip_id: None,
        allow_standard_human_requested: false,
        trusted_requesters: loaded_policy.policy.trusted_requesters.clone(),
    };
    let eligibility_report = evaluate_eligibility(&elig_input, &EligibilityGuards::default());

    let (normalized_providers, same_provider_duplicate) =
        detect_same_provider_duplicate(&opts.reviewers);
    let recorded_at_epoch_sec = commit_timestamp_epoch_sec(&opts.repo_root, &head_sha);
    let unit_id = opts.unit_id.clone().unwrap_or_else(|| head_sha.clone());

    let record = ShadowEvalRecord {
        schema: SHADOW_RECORD_SCHEMA.to_string(),
        unit_id,
        base_sha,
        head_sha,
        policy_sha256: loaded_policy.policy_sha256,
        mode: loaded_policy.policy.mode,
        tier: tier_outcome.tier,
        diff_loc,
        size_stratum,
        eligibility: eligibility_report.eligibility,
        eligibility_reasons: eligibility_report.reasons,
        reviewers: opts.reviewers.clone(),
        normalized_providers,
        same_provider_duplicate,
        recorded_at_epoch_sec,
        merge_behavior_altered: false,
    };

    append_shadow_record(&opts.ledger_path, &record)?;
    Ok(ShadowRecordResult {
        schema: SHADOW_RECORD_SCHEMA.to_string(),
        disabled: false,
        mode: Some(record.mode),
        ledger_path: opts.ledger_path.display().to_string(),
        merge_behavior_altered: false,
        record: Some(record),
    })
}

pub fn parse_shadow_ledger_jsonl(raw: &str) -> Result<Vec<ShadowEvalRecord>, String> {
    let mut records = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec: ShadowEvalRecord = serde_json::from_str(trimmed)
            .map_err(|err| format!("invalid shadow ledger JSON on line {}: {err}", idx + 1))?;
        records.push(rec);
    }
    Ok(records)
}

pub fn parse_metric_units_jsonl(raw: &str) -> Result<Vec<UnitMetricsRecord>, String> {
    let mut units = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let unit: UnitMetricsRecord = serde_json::from_str(trimmed)
            .map_err(|err| format!("invalid metric unit JSON on line {}: {err}", idx + 1))?;
        units.push(unit);
    }
    Ok(units)
}

fn find_attributed_commit<'a>(
    repo_root: &Path,
    tip_sha: &str,
    head_sha: &str,
    commits_by_sha: &'a BTreeMap<&str, &'a AttributedCommit>,
) -> Option<&'a AttributedCommit> {
    if let Some(direct) = commits_by_sha.get(head_sha) {
        return Some(*direct);
    }
    let range = format!("{head_sha}..{tip_sha}");
    let out = run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "rev-list",
            "--ancestry-path",
            "--merges",
            "--reverse",
            &range,
        ],
    )
    .ok()?;
    for line in out.lines() {
        let sha = line.trim();
        if let Some(found) = commits_by_sha.get(sha) {
            return Some(*found);
        }
    }
    None
}

pub fn link_shadow_ledger(opts: &ShadowLinkOptions) -> Result<ShadowLinkResult, String> {
    if opts.class_b_disabled {
        return Ok(ShadowLinkResult {
            schema: SHADOW_LINK_SCHEMA.to_string(),
            disabled: true,
            head_sha: String::new(),
            ledger_records: 0,
            linked_units: 0,
            followup_fix_true_count: 0,
            followup_fix_false_count: 0,
            out_units_path: opts.out_units_path.display().to_string(),
        });
    }

    let raw_ledger = fs::read_to_string(&opts.ledger_path).map_err(|err| {
        format!(
            "failed to read shadow ledger {}: {err}",
            opts.ledger_path.display()
        )
    })?;
    let raw_records = parse_shadow_ledger_jsonl(&raw_ledger)?;
    let ledger_records = raw_records.len();

    let mut dedup_order: Vec<String> = Vec::new();
    let mut latest_by_unit_id: BTreeMap<String, ShadowEvalRecord> = BTreeMap::new();
    for rec in raw_records {
        if !latest_by_unit_id.contains_key(&rec.unit_id) {
            dedup_order.push(rec.unit_id.clone());
        }
        latest_by_unit_id.insert(rec.unit_id.clone(), rec);
    }

    let attr_opts = AttributeOptions {
        head_ref: opts.base_ref.clone(),
        max_commits: opts.max_commits.max(1),
        window_days: opts.window_days,
        class_b_disabled: false,
        ..AttributeOptions::default()
    };
    let attr_report = attribute_repo(&opts.repo_root, &attr_opts)?;
    let commits_by_sha: BTreeMap<&str, &AttributedCommit> = attr_report
        .commits
        .iter()
        .map(|commit| (commit.sha.as_str(), commit))
        .collect();

    let mut units: Vec<UnitMetricsRecord> = Vec::with_capacity(dedup_order.len());
    let mut followup_fix_true_count = 0usize;
    let mut followup_fix_false_count = 0usize;

    for unit_id in dedup_order {
        let Some(rec) = latest_by_unit_id.remove(&unit_id) else {
            continue;
        };
        let matched = find_attributed_commit(
            &opts.repo_root,
            &attr_report.head_sha,
            &rec.head_sha,
            &commits_by_sha,
        );
        let followup_fix_within_14d =
            matched.is_some_and(|commit| commit.followup_fix_within_window_upper_bound);
        if followup_fix_within_14d {
            followup_fix_true_count += 1;
        } else {
            followup_fix_false_count += 1;
        }
        let auto_merged = match rec.mode {
            GateMode::Shadow => false,
            GateMode::Enforce => rec.eligibility == MergeEligibility::Auto,
        };
        let coverage_terminal = if rec.eligibility == MergeEligibility::Auto {
            Some(CoverageTerminal::Complete)
        } else {
            None
        };
        units.push(UnitMetricsRecord {
            unit_id: rec.unit_id,
            tier: rec.tier,
            eligibility: Some(rec.eligibility),
            auto_merged,
            followup_fix_within_14d,
            review_evaluated: true,
            merged_at_epoch_sec: Some(rec.recorded_at_epoch_sec),
            coverage_terminal,
            diff_loc: Some(rec.diff_loc),
            ..UnitMetricsRecord::default()
        });
    }

    if let Some(parent) = opts.out_units_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create output directory {}: {err}",
                parent.display()
            )
        })?;
    }
    let mut buf = String::new();
    for unit in &units {
        let line = serde_json::to_string(unit)
            .map_err(|err| format!("failed to serialize metric unit: {err}"))?;
        buf.push_str(&line);
        buf.push('\n');
    }
    fs::write(&opts.out_units_path, buf).map_err(|err| {
        format!(
            "failed to write linked units {}: {err}",
            opts.out_units_path.display()
        )
    })?;

    Ok(ShadowLinkResult {
        schema: SHADOW_LINK_SCHEMA.to_string(),
        disabled: false,
        head_sha: attr_report.head_sha,
        ledger_records,
        linked_units: units.len(),
        followup_fix_true_count,
        followup_fix_false_count,
        out_units_path: opts.out_units_path.display().to_string(),
    })
}

pub fn breaker_events_from_units(
    units: Vec<UnitMetricsRecord>,
    thresholds: &BreakerThresholds,
    generation: u64,
) -> Vec<BreakerEvent> {
    let input = MetricsInput {
        units,
        extra_findings: Vec::new(),
        clean_change_samples: None,
    };
    let snapshot = snapshot_from_metrics_input(&input, thresholds);
    vec![BreakerEvent::InputObserved {
        generation,
        metrics_snapshot: snapshot,
    }]
}
