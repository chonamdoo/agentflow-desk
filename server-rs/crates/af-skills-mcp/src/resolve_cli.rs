use std::fs;
use std::path::{Path, PathBuf};

use af_skill_bundle::auto_resolve::{
    AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, MAX_AUTO_SKILLS_LIMIT, resolve_auto_skills,
};
use af_skill_bundle::fs_no_follow::read_utf8_no_follow_ancestors;
use af_skill_bundle::verify::{
    CheckStatus, LoadedSkillReceiptEntry, TestDiffStatus, TestExecutionEvidence, VerifyOptions,
    VerifyVerdict, validate_git_base_ref, verify_workspace_diff,
};
use serde_json::{Value, json};

use crate::catalog::canonical_skill_uri;
use crate::receipts::{RECEIPT_KIND_LOAD, SkillInvocationReceipt};

const MAX_RECEIPT_LOG_READ_BYTES: u64 = 1024 * 1024;

const RESOLVE_USAGE: &str = "Usage:
  desk-skills resolve --workspace <path> [--task <coding|code_review|general>] [--query <q>] [--limit <1..20>] [--json]
  desk-skills verify --workspace <path> [--task <coding|code_review|general>] [--base <ref>] [--query <q>] [--limit <1..20>] [--loaded-receipt <slug@sha256>]... [--receipt-log <path>] [--test-evidence <path>] [--require-receipt] [--require-tests] [--json]

  --base accepts a single Git revision, not a revision range.
  The digest covers HEAD, base, the tracked diff and scanned untracked source files.
  Untracked non-source files are outside its scope. Default verification checks static rules.
  --require-tests checks changed files. A changed test file alone remains advisory_only.
  --test-evidence reads JSON with executed, exitCode, passedCount, failedCount, skippedCount,
  filterMatched and inputDigest from testEvidence.inputDigest for the same verification input.
  Optional preFixExitCode and preFixFailedCount describe the earlier failure.
  Caller reports cannot verify execution. Exit 0 includes advisory_only. No test command runs.";

/// Outcome of `desk-skills resolve` or `desk-skills verify`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveCliOutcome {
    pub output: String,
    pub exit_code: u8,
}

/// Failure separating CLI usage errors (exit code 2) from runtime failures (exit code 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveCliError {
    Usage(String),
    Failed(String),
}

/// Returns true when the first CLI argument selects `resolve` or `verify`.
pub fn is_resolve_or_verify_command(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("resolve" | "verify"))
}

/// Executes `desk-skills resolve` or `desk-skills verify` offline against the embedded skill registry.
pub fn run_resolve_or_verify_cli(args: &[String]) -> Result<ResolveCliOutcome, ResolveCliError> {
    let subcmd = args.first().map(String::as_str);
    let rest = args.get(1..).unwrap_or_default();
    match subcmd {
        Some("resolve") => run_resolve(rest),
        Some("verify") => run_verify(rest),
        _ => Err(ResolveCliError::Usage(RESOLVE_USAGE.to_string())),
    }
}

struct CommonArgs {
    workspace: PathBuf,
    task_kind: AutoSkillTaskKind,
    query: Option<String>,
    limit: usize,
    base_ref: Option<String>,
    require_tests: bool,
    require_receipt: bool,
    loaded_receipts: Vec<LoadedSkillReceiptEntry>,
    receipt_log: Option<PathBuf>,
    test_evidence: Option<PathBuf>,
    json_output: bool,
}

fn next_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, ResolveCliError> {
    let Some(val) = args.get(*idx + 1) else {
        return Err(ResolveCliError::Usage(format!(
            "Flag '{flag}' requires a value\n{RESOLVE_USAGE}"
        )));
    };
    if val.is_empty() {
        return Err(ResolveCliError::Usage(format!(
            "Flag '{flag}' requires a non-empty value\n{RESOLVE_USAGE}"
        )));
    }
    *idx += 1;
    Ok(val.clone())
}

fn read_receipt_log_entries(path: &Path) -> Result<Vec<LoadedSkillReceiptEntry>, ResolveCliError> {
    let raw = read_utf8_no_follow_ancestors(path, MAX_RECEIPT_LOG_READ_BYTES).map_err(|err| {
        ResolveCliError::Failed(format!("Failed to read receipt log '{}': {err}", path.display()))
    })?;
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_str::<SkillInvocationReceipt>(trimmed) {
            if parsed.effective_kind() != RECEIPT_KIND_LOAD {
                continue;
            }
            let digest = parsed
                .sha256
                .as_deref()
                .map(|d| d.strip_prefix("sha256:").unwrap_or(d))
                .unwrap_or_default();
            if parsed.slug.is_empty() || digest.is_empty() {
                continue;
            }
            entries.push(LoadedSkillReceiptEntry {
                slug: parsed.slug.clone(),
                version: String::new(),
                sha256: digest.to_string(),
                pinned_ref: format!("{}@sha256:{digest}", parsed.slug),
                source: format!("mcp_receipt:{}", parsed.method),
            });
        } else if let Ok(host_entry) = serde_json::from_str::<LoadedSkillReceiptEntry>(trimmed) {
            if !host_entry.slug.is_empty() && !host_entry.sha256.is_empty() {
                entries.push(host_entry);
            }
        } else {
            return Err(ResolveCliError::Failed(
                "Invalid receipt JSONL entry".to_string(),
            ));
        }
    }
    Ok(entries)
}

fn read_test_evidence(path: &Path) -> Result<TestExecutionEvidence, ResolveCliError> {
    let raw = read_utf8_no_follow_ancestors(path, MAX_RECEIPT_LOG_READ_BYTES).map_err(|err| {
        ResolveCliError::Failed(format!(
            "Failed to read test evidence '{}': {err}",
            path.display()
        ))
    })?;
    serde_json::from_str::<TestExecutionEvidence>(&raw).map_err(|err| {
        ResolveCliError::Failed(format!(
            "Invalid test evidence JSON '{}': {err}",
            path.display()
        ))
    })
}

fn parse_common_args(
    args: &[String],
    allow_verify_flags: bool,
) -> Result<CommonArgs, ResolveCliError> {
    let mut workspace: Option<PathBuf> = None;
    let mut task_kind = AutoSkillTaskKind::Coding;
    let mut query: Option<String> = None;
    let mut limit = DEFAULT_MAX_AUTO_SKILLS;
    let mut base_ref: Option<String> = None;
    let mut require_tests = false;
    let mut require_receipt = false;
    let mut loaded_receipts = Vec::new();
    let mut receipt_log: Option<PathBuf> = None;
    let mut test_evidence: Option<PathBuf> = None;
    let mut json_output = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" => {
                if workspace.is_some() {
                    return Err(ResolveCliError::Usage(
                        "Duplicate '--workspace' flag".to_string(),
                    ));
                }
                workspace = Some(PathBuf::from(next_value(args, &mut i, "--workspace")?));
            }
            "--task" => {
                let raw = next_value(args, &mut i, "--task")?;
                task_kind = AutoSkillTaskKind::parse(&raw).ok_or_else(|| {
                    ResolveCliError::Usage(format!(
                        "Unsupported --task '{raw}': expected coding, code_review, or general"
                    ))
                })?;
            }
            "--query" => {
                query = Some(next_value(args, &mut i, "--query")?);
            }
            "--limit" => {
                let raw = next_value(args, &mut i, "--limit")?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    ResolveCliError::Usage(format!(
                        "Invalid --limit '{raw}': expected integer 1..={MAX_AUTO_SKILLS_LIMIT}"
                    ))
                })?;
                if parsed == 0 || parsed > MAX_AUTO_SKILLS_LIMIT {
                    return Err(ResolveCliError::Usage(format!(
                        "--limit must be between 1 and {MAX_AUTO_SKILLS_LIMIT}"
                    )));
                }
                limit = parsed;
            }
            "--base" if allow_verify_flags => {
                let raw = next_value(args, &mut i, "--base")?;
                let validated = validate_git_base_ref(&raw)
                    .map_err(|err| ResolveCliError::Usage(err.to_string()))?;
                base_ref = Some(validated.to_string());
            }
            "--loaded-receipt" if allow_verify_flags => {
                let raw = next_value(args, &mut i, "--loaded-receipt")?;
                let entry = LoadedSkillReceiptEntry::parse_pin(&raw, "host_cli_receipt")
                    .ok_or_else(|| {
                        ResolveCliError::Usage(format!(
                            "Invalid --loaded-receipt '{raw}': expected <slug>@sha256:<hex>"
                        ))
                    })?;
                loaded_receipts.push(entry);
            }
            "--receipt-log" if allow_verify_flags => {
                receipt_log = Some(PathBuf::from(next_value(args, &mut i, "--receipt-log")?));
            }
            "--test-evidence" if allow_verify_flags => {
                if test_evidence.is_some() {
                    return Err(ResolveCliError::Usage(
                        "Duplicate '--test-evidence' flag".to_string(),
                    ));
                }
                test_evidence = Some(PathBuf::from(next_value(args, &mut i, "--test-evidence")?));
            }
            "--require-receipt" if allow_verify_flags => {
                require_receipt = true;
            }
            "--require-tests" if allow_verify_flags => {
                require_tests = true;
            }
            "--json" => {
                json_output = true;
            }
            other => {
                return Err(ResolveCliError::Usage(format!(
                    "Unsupported argument '{other}'\n{RESOLVE_USAGE}"
                )));
            }
        }
        i += 1;
    }

    let workspace = workspace.ok_or_else(|| {
        ResolveCliError::Usage(format!("Missing required '--workspace <path>'\n{RESOLVE_USAGE}"))
    })?;
    let meta = fs::symlink_metadata(&workspace).map_err(|err| {
        ResolveCliError::Failed(format!("Invalid workspace '{}': {err}", workspace.display()))
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ResolveCliError::Failed(format!(
            "Workspace must be a non-symlink directory: {}",
            workspace.display()
        )));
    }

    Ok(CommonArgs {
        workspace,
        task_kind,
        query,
        limit,
        base_ref,
        require_tests,
        require_receipt,
        loaded_receipts,
        receipt_log,
        test_evidence,
        json_output,
    })
}

fn run_resolve(args: &[String]) -> Result<ResolveCliOutcome, ResolveCliError> {
    let parsed = parse_common_args(args, false)?;
    let resolution = resolve_auto_skills(
        &parsed.workspace,
        parsed.task_kind,
        parsed.query.as_deref(),
        parsed.limit,
    )
    .map_err(|err| ResolveCliError::Failed(err.to_string()))?;

    if parsed.json_output {
        let skills_json: Vec<Value> = resolution
            .skills
            .iter()
            .map(|skill| {
                json!({
                    "uri": canonical_skill_uri(&skill.id, &skill.version),
                    "id": skill.id,
                    "version": skill.version,
                    "name": skill.name,
                    "description": skill.description,
                    "sha256": skill.sha256,
                    "pinnedRef": skill.pinned_ref(),
                    "score": skill.score,
                    "reasons": skill.reasons,
                    "matchedStacks": skill.matched_stacks,
                    "bodyBytes": skill.body_bytes,
                    "instructionsMd": skill.instructions_md,
                })
            })
            .collect();
        let payload = json!({
            "workspace": parsed.workspace.display().to_string(),
            "taskKind": resolution.task_kind,
            "detectedStacks": resolution.detected_stacks,
            "totalBodyBytes": resolution.total_body_bytes,
            "byteBudget": resolution.byte_budget,
            "truncatedByBudget": resolution.truncated_by_budget,
            "skills": skills_json,
        });
        let encoded = serde_json::to_string_pretty(&payload)
            .map_err(|err| ResolveCliError::Failed(err.to_string()))?;
        return Ok(ResolveCliOutcome {
            output: encoded,
            exit_code: 0,
        });
    }

    let stacks_line = if resolution.detected_stacks.is_empty() {
        "none".to_string()
    } else {
        resolution
            .detected_stacks
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut lines = vec![format!(
        "workspace={} task={} stacks=[{}]",
        parsed.workspace.display(),
        resolution.task_kind.as_str(),
        stacks_line
    )];
    for skill in &resolution.skills {
        lines.push(format!(
            "- {} (v{}, score={}, bytes={}): {}",
            skill.pinned_ref(),
            skill.version,
            skill.score,
            skill.body_bytes,
            skill.description
        ));
    }
    Ok(ResolveCliOutcome {
        output: lines.join("\n"),
        exit_code: 0,
    })
}

fn run_verify(args: &[String]) -> Result<ResolveCliOutcome, ResolveCliError> {
    let mut parsed = parse_common_args(args, true)?;
    if let Some(ref log_path) = parsed.receipt_log {
        let log_entries = read_receipt_log_entries(log_path)?;
        parsed.loaded_receipts.extend(log_entries);
    }
    let test_execution = parsed
        .test_evidence
        .as_deref()
        .map(read_test_evidence)
        .transpose()?;
    let options = VerifyOptions {
        disabled_checks: Default::default(),
        require_test_evidence: parsed.require_tests,
        require_loaded_receipt: parsed.require_receipt,
        loaded_receipt: parsed.loaded_receipts,
        test_execution,
        max_skills: Some(parsed.limit),
    };
    let report = verify_workspace_diff(
        &parsed.workspace,
        parsed.task_kind,
        parsed.base_ref.as_deref(),
        parsed.query.as_deref(),
        &options,
    )
    .map_err(|err| ResolveCliError::Failed(err.to_string()))?;

    let exit_code = u8::try_from(report.exit_code).unwrap_or(1);
    if parsed.json_output {
        let encoded = serde_json::to_string_pretty(&report)
            .map_err(|err| ResolveCliError::Failed(err.to_string()))?;
        return Ok(ResolveCliOutcome {
            output: encoded,
            exit_code,
        });
    }

    let verdict_label = match report.verdict {
        VerifyVerdict::Verified => "verified",
        VerifyVerdict::AdvisoryOnly => "advisory_only",
        VerifyVerdict::Blocked => "blocked",
    };
    let diff_label = match report.test_evidence.diff_status {
        TestDiffStatus::NoProdChanges => "no_prod_changes",
        TestDiffStatus::TestFileChanged => "test_file_changed",
        TestDiffStatus::NoTestFileChange => "no_test_file_change",
    };
    let exit_code_label = report
        .test_evidence
        .exit_code
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let passed_label = report
        .test_evidence
        .passed_count
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let failed_label = report
        .test_evidence
        .failed_count
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let skipped_label = report
        .test_evidence
        .skipped_count
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let filter_matched_label = report
        .test_evidence
        .filter_matched
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let input_matched_label = report
        .test_evidence
        .input_matched
        .map_or_else(|| "none".to_string(), |value| value.to_string());
    let source_label = if report.test_evidence.self_reported {
        "caller_reported"
    } else {
        "none"
    };
    let mut lines = vec![
        format!(
            "verify workspace={} task={} verdict={} receipts={} exit_code={}",
            report.workspace,
            report.task_kind.as_str(),
            verdict_label,
            report.loaded_receipt.len(),
            report.exit_code
        ),
        format!(
            "test_evidence diff={} execution={} source={} executed={} exit_code={} passed={} failed={} skipped={} filter_matched={} input_matched={} defect_reproduced={} execution_verified={} file_change_only={} input={}",
            diff_label,
            report.test_evidence.execution_status.as_str(),
            source_label,
            report.test_evidence.executed,
            exit_code_label,
            passed_label,
            failed_label,
            skipped_label,
            filter_matched_label,
            input_matched_label,
            report.test_evidence.defect_reproduced_before_fix,
            report.test_evidence.execution_verified,
            report.test_evidence.file_change_only,
            report.test_evidence.input_digest
        ),
    ];
    for check in &report.compliance_checks {
        let status_label = match check.status {
            CheckStatus::Passed => "passed",
            CheckStatus::Failed => "failed",
            CheckStatus::NeedsTestEvidence => "needs_test_evidence",
            CheckStatus::AdvisoryOnly => "advisory_only",
            CheckStatus::Disabled => "disabled",
        };
        lines.push(format!(
            "- [{}] {} ({})",
            status_label, check.skill_slug, check.check_id
        ));
        for item in &check.evidence {
            lines.push(format!("    {item}"));
        }
    }
    if !report.advisory_only.is_empty() {
        lines.push(format!(
            "- [advisory_only] {}",
            report.advisory_only.join(", ")
        ));
    }
    Ok(ResolveCliOutcome {
        output: lines.join("\n"),
        exit_code,
    })
}
