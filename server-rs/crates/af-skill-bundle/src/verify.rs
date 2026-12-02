use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::auto_resolve::{
    AutoSkillResolution, AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, ResolvedAutoSkill,
    WorkspaceStack, resolve_auto_skills,
};

/// Check ID for lint and type suppression directives (`comment-authoring-discipline`).
pub const CHECK_NO_LINT_SUPPRESSION: &str = "no_lint_suppression_directives";
/// Check ID for unsafe Kotlin coroutine scope/blocking patterns (`GlobalScope`, `runBlocking`).
pub const CHECK_KOTLIN_CONCURRENCY: &str = "kotlin_no_global_scope_or_run_blocking";
/// Check ID for explicit TypeScript `any` escape hatches.
pub const CHECK_TS_NO_EXPLICIT_ANY: &str = "ts_no_explicit_any_suppression";
/// Check ID for Dart analyzer ignore directives.
pub const CHECK_DART_NO_IGNORE: &str = "dart_no_ignore_directives";
/// Check ID for bare Python `except:` clauses.
pub const CHECK_PYTHON_NO_BARE_EXCEPT: &str = "python_no_bare_except";
/// Check ID for hardcoded credentials and private keys.
pub const CHECK_NO_HARDCODED_SECRET: &str = "no_hardcoded_secret_assignment";
/// Check ID verifying that production source edits include accompanying test evidence.
pub const CHECK_TEST_EVIDENCE: &str = "source_changes_have_test_evidence";
/// Check ID verifying that host/MCP loaded-skill receipts were recorded.
pub const CHECK_LOADED_RECEIPT: &str = "loaded_receipt_present";

/// Outcome status of one deterministic compliance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    NeedsTestEvidence,
    AdvisoryOnly,
}

/// Top-level verification verdict separating verified compliance from advisory-only and blocked states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyVerdict {
    Verified,
    AdvisoryOnly,
    Blocked,
}

/// Host- or MCP-recorded proof that a specific immutable `slug@sha256` skill was loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSkillReceiptEntry {
    pub slug: String,
    pub version: String,
    pub sha256: String,
    pub pinned_ref: String,
    pub source: String,
}

impl LoadedSkillReceiptEntry {
    /// Builds a receipt entry from a resolved embedded skill and a host/MCP source label.
    pub fn from_resolved(skill: &ResolvedAutoSkill, source: &str) -> Self {
        Self {
            slug: skill.id.clone(),
            version: skill.version.clone(),
            sha256: skill.sha256.clone(),
            pinned_ref: skill.pinned_ref(),
            source: source.to_string(),
        }
    }

    /// Parses a `<slug>@sha256:<hex>` (or `<slug>@<hex>`) pin string into a receipt entry.
    pub fn parse_pin(raw: &str, source: &str) -> Option<Self> {
        let (slug, digest_raw) = raw.trim().split_once('@')?;
        let slug = slug.trim();
        let digest = digest_raw.trim().strip_prefix("sha256:").unwrap_or(digest_raw.trim());
        if slug.is_empty() || digest.is_empty() {
            return None;
        }
        Some(Self {
            slug: slug.to_string(),
            version: String::new(),
            sha256: digest.to_string(),
            pinned_ref: format!("{slug}@sha256:{digest}"),
            source: source.to_string(),
        })
    }
}

/// One structured skill compliance check entry in a verification report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillComplianceCheck {
    pub skill_slug: String,
    pub check_id: String,
    pub status: CheckStatus,
    pub evidence: Vec<String>,
}

/// Machine-readable report separating host `loadedReceipt`, deterministic `complianceChecks`, and `advisoryOnly` skills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillVerifyReport {
    pub workspace: String,
    pub task_kind: AutoSkillTaskKind,
    pub detected_stacks: Vec<WorkspaceStack>,
    pub resolved_skills: Vec<String>,
    pub loaded_receipt: Vec<LoadedSkillReceiptEntry>,
    pub compliance_checks: Vec<SkillComplianceCheck>,
    pub advisory_only: Vec<String>,
    pub verdict: VerifyVerdict,
    pub exit_code: i32,
}

/// Options controlling deterministic compliance verification behavior.
#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    pub disabled_checks: BTreeSet<String>,
    pub require_test_evidence: bool,
    pub require_loaded_receipt: bool,
    pub loaded_receipt: Vec<LoadedSkillReceiptEntry>,
    pub max_skills: Option<usize>,
}

#[derive(Debug, Clone)]
struct AddedDiffLine {
    path: String,
    line_number: usize,
    content: String,
}

fn parse_hunk_new_start(header: &str) -> Option<usize> {
    let plus_part = header.split('+').nth(1)?;
    let num_part = plus_part.split([',', ' ']).next()?;
    num_part.parse::<usize>().ok()
}

fn parse_unified_diff_added_lines(diff_text: &str) -> Vec<AddedDiffLine> {
    let mut out = Vec::new();
    let mut current_path: Option<String> = None;
    let mut next_line_no = 0usize;

    for raw_line in diff_text.lines() {
        if let Some(rest) = raw_line.strip_prefix("+++ ") {
            let trimmed = rest.trim();
            if trimmed == "/dev/null" {
                current_path = None;
            } else {
                let normalized = trimmed.strip_prefix("b/").unwrap_or(trimmed);
                current_path = Some(normalized.to_string());
            }
            continue;
        }
        if raw_line.starts_with("@@ ") {
            if let Some(start) = parse_hunk_new_start(raw_line) {
                next_line_no = start;
            }
            continue;
        }
        if raw_line.starts_with("+++")
            || raw_line.starts_with("---")
            || raw_line.starts_with("diff --git")
        {
            continue;
        }
        if let Some(added) = raw_line.strip_prefix('+') {
            if let Some(ref path) = current_path {
                out.push(AddedDiffLine {
                    path: path.clone(),
                    line_number: next_line_no.max(1),
                    content: added.to_string(),
                });
            }
            next_line_no = next_line_no.saturating_add(1);
        } else if raw_line.starts_with(' ') {
            next_line_no = next_line_no.saturating_add(1);
        }
    }

    out
}

fn is_source_code_path(path: &str) -> bool {
    matches!(
        Path::new(path).extension().and_then(|e| e.to_str()),
        Some("rs" | "kt" | "kts" | "ts" | "tsx" | "js" | "jsx" | "swift" | "py" | "dart")
    )
}

fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("/test/")
        || lower.starts_with("test/")
        || lower.contains("/androidtest/")
        || lower.contains("/__tests__/")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_test.py")
        || lower.ends_with("_test.dart")
        || lower.ends_with("test.kt")
        || lower.ends_with("spec.kt")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with("tests.swift")
}

fn is_gradle_build_script(path: &str) -> bool {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    file_name == "build.gradle.kts" || file_name == "settings.gradle.kts"
}

fn find_lint_suppression_marker(content: &str) -> Option<&'static str> {
    let markers = [
        "#[allow(",
        "#[expect(",
        "@ts-ignore",
        "@ts-expect-error",
        "@ts-nocheck",
        "eslint-disable",
        "biome-ignore",
        "@Suppress",
        "# noqa",
        "# type: ignore",
        "// ignore:",
        "// ignore_for_file:",
    ];
    markers.into_iter().find(|marker| content.contains(marker))
}

fn has_explicit_ts_any(content: &str) -> bool {
    if content.contains(" as any") || content.contains(" as any;") || content.contains(" as any)") {
        return true;
    }
    let bytes = content.as_bytes();
    let needle = b": any";
    for idx in 0..bytes.len() {
        if bytes[idx..].starts_with(needle) {
            let after = bytes.get(idx + needle.len()).copied();
            let boundary = match after {
                None => true,
                Some(b) => !b.is_ascii_alphanumeric() && b != b'_',
            };
            if boundary {
                return true;
            }
        }
    }
    false
}

fn contains_aws_access_key(content: &str) -> bool {
    let bytes = content.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    for idx in 0..=bytes.len() - 20 {
        if &bytes[idx..idx + 4] == b"AKIA"
            && bytes[idx + 4..idx + 20]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn find_hardcoded_secret_marker(content: &str) -> Option<&'static str> {
    if content.contains("-----BEGIN RSA PRIVATE KEY-----")
        || content.contains("-----BEGIN EC PRIVATE KEY-----")
        || content.contains("-----BEGIN OPENSSH PRIVATE KEY-----")
        || content.contains("-----BEGIN PRIVATE KEY-----")
    {
        return Some("private_key_block");
    }
    if contains_aws_access_key(content) {
        return Some("aws_access_key_id");
    }
    if content.contains("sk_live_") {
        return Some("live_secret_key");
    }
    if content.contains("ghp_") {
        return Some("github_pat_token");
    }
    None
}

fn run_check_no_lint_suppression(lines: &[AddedDiffLine]) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        if !is_source_code_path(&line.path) {
            continue;
        }
        if let Some(marker) = find_lint_suppression_marker(&line.content) {
            evidence.push(format!(
                "{}:{}: forbidden suppression '{marker}'",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: "comment-authoring-discipline".to_string(),
        check_id: CHECK_NO_LINT_SUPPRESSION.to_string(),
        status,
        evidence,
    }
}

fn run_check_kotlin_concurrency(skill_slug: &str, lines: &[AddedDiffLine]) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        let is_kotlin = line.path.ends_with(".kt")
            || (line.path.ends_with(".kts") && !is_gradle_build_script(&line.path));
        if !is_kotlin || is_test_path(&line.path) {
            continue;
        }
        if line.content.contains("GlobalScope.launch")
            || line.content.contains("GlobalScope.async")
        {
            evidence.push(format!(
                "{}:{}: GlobalScope coroutine launch",
                line.path, line.line_number
            ));
        }
        if line.content.contains("runBlocking(") || line.content.contains("runBlocking {") {
            evidence.push(format!(
                "{}:{}: blocking runBlocking call in production Kotlin",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_KOTLIN_CONCURRENCY.to_string(),
        status,
        evidence,
    }
}

fn run_check_ts_no_explicit_any(skill_slug: &str, lines: &[AddedDiffLine]) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        let is_ts = line.path.ends_with(".ts") || line.path.ends_with(".tsx");
        if !is_ts || is_test_path(&line.path) {
            continue;
        }
        if has_explicit_ts_any(&line.content) {
            evidence.push(format!(
                "{}:{}: explicit TypeScript 'any'",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_TS_NO_EXPLICIT_ANY.to_string(),
        status,
        evidence,
    }
}

fn run_check_dart_no_ignore(skill_slug: &str, lines: &[AddedDiffLine]) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        if !line.path.ends_with(".dart") {
            continue;
        }
        if line.content.contains("// ignore:") || line.content.contains("// ignore_for_file:") {
            evidence.push(format!(
                "{}:{}: Dart analyzer ignore directive",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_DART_NO_IGNORE.to_string(),
        status,
        evidence,
    }
}

fn run_check_python_no_bare_except(
    skill_slug: &str,
    lines: &[AddedDiffLine],
) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        if !line.path.ends_with(".py") || is_test_path(&line.path) {
            continue;
        }
        if line.content.trim() == "except:" {
            evidence.push(format!(
                "{}:{}: bare 'except:' swallows SystemExit/KeyboardInterrupt",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_PYTHON_NO_BARE_EXCEPT.to_string(),
        status,
        evidence,
    }
}

fn run_check_no_hardcoded_secret(
    skill_slug: &str,
    lines: &[AddedDiffLine],
) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        if is_test_path(&line.path) {
            continue;
        }
        if let Some(kind) = find_hardcoded_secret_marker(&line.content) {
            evidence.push(format!(
                "{}:{}: hardcoded secret pattern ({kind})",
                line.path, line.line_number
            ));
        }
    }
    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_NO_HARDCODED_SECRET.to_string(),
        status,
        evidence,
    }
}

fn line_contains_test_marker(content: &str) -> bool {
    let trimmed = content.trim();
    trimmed.starts_with("#[test]")
        || trimmed.starts_with("#[tokio::test")
        || trimmed.starts_with("def test_")
        || trimmed.starts_with("@Test")
        || trimmed.starts_with("test(")
        || trimmed.starts_with("it(")
        || trimmed.starts_with("testWidgets(")
}

fn run_check_test_evidence(
    skill_slug: &str,
    lines: &[AddedDiffLine],
    require_test_evidence: bool,
) -> SkillComplianceCheck {
    let mut touched_prod_sources = BTreeSet::new();
    let mut has_test_edit = false;

    for line in lines {
        if !is_source_code_path(&line.path) {
            continue;
        }
        if is_test_path(&line.path) || line_contains_test_marker(&line.content) {
            has_test_edit = true;
        } else {
            touched_prod_sources.insert(line.path.clone());
        }
    }

    if touched_prod_sources.is_empty() || has_test_edit {
        return SkillComplianceCheck {
            skill_slug: skill_slug.to_string(),
            check_id: CHECK_TEST_EVIDENCE.to_string(),
            status: CheckStatus::Passed,
            evidence: Vec::new(),
        };
    }

    let evidence: Vec<String> = touched_prod_sources
        .into_iter()
        .map(|p| format!("{p}: production source changed without accompanying test diff"))
        .collect();
    let status = if require_test_evidence {
        CheckStatus::Failed
    } else {
        CheckStatus::NeedsTestEvidence
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_TEST_EVIDENCE.to_string(),
        status,
        evidence,
    }
}

fn check_id_for_skill(skill_id: &str) -> Option<&'static str> {
    match skill_id {
        "comment-authoring-discipline" => Some(CHECK_NO_LINT_SUPPRESSION),
        "android-clean-architecture"
        | "android-code-review"
        | "android-guides"
        | "android-clean-presentation-architecture"
        | "kotlin-backend-development-guide"
        | "kotlin-backend-hexagonal-architecture" => Some(CHECK_KOTLIN_CONCURRENCY),
        "typescript-development-guide"
        | "react-development-guide"
        | "react-native-development-guide" => Some(CHECK_TS_NO_EXPLICIT_ANY),
        "dart-development-guide" | "flutter-development-guide" => Some(CHECK_DART_NO_IGNORE),
        "python-development-guide" | "python-api-clean-architecture" => {
            Some(CHECK_PYTHON_NO_BARE_EXCEPT)
        }
        "security-audit" => Some(CHECK_NO_HARDCODED_SECRET),
        "code-generation-discipline" | "tdd" => Some(CHECK_TEST_EVIDENCE),
        _ => None,
    }
}

/// Evaluates deterministic compliance rules against unified diff text for a pre-resolved skill set.
pub fn verify_diff_text(
    workspace_label: &str,
    resolution: &AutoSkillResolution,
    diff_text: &str,
    options: &VerifyOptions,
) -> SkillVerifyReport {
    let added_lines = parse_unified_diff_added_lines(diff_text);
    let mut executed_checks = BTreeSet::new();
    let mut compliance_checks = Vec::new();
    let mut advisory_only = Vec::new();
    let mut resolved_skills = Vec::with_capacity(resolution.skills.len());

    if options.require_loaded_receipt && options.loaded_receipt.is_empty() {
        compliance_checks.push(SkillComplianceCheck {
            skill_slug: "host-receipt".to_string(),
            check_id: CHECK_LOADED_RECEIPT.to_string(),
            status: CheckStatus::Failed,
            evidence: vec![
                "No host- or MCP-recorded slug@sha256 loadedReceipt was supplied".to_string(),
            ],
        });
    }

    for skill in &resolution.skills {
        resolved_skills.push(skill.id.clone());
        let Some(check_id) = check_id_for_skill(&skill.id) else {
            advisory_only.push(skill.id.clone());
            continue;
        };

        if options.disabled_checks.contains(check_id) {
            continue;
        }
        if !executed_checks.insert(check_id) {
            advisory_only.push(skill.id.clone());
            continue;
        }

        let result = match check_id {
            CHECK_NO_LINT_SUPPRESSION => run_check_no_lint_suppression(&added_lines),
            CHECK_KOTLIN_CONCURRENCY => run_check_kotlin_concurrency(&skill.id, &added_lines),
            CHECK_TS_NO_EXPLICIT_ANY => run_check_ts_no_explicit_any(&skill.id, &added_lines),
            CHECK_DART_NO_IGNORE => run_check_dart_no_ignore(&skill.id, &added_lines),
            CHECK_PYTHON_NO_BARE_EXCEPT => run_check_python_no_bare_except(&skill.id, &added_lines),
            CHECK_NO_HARDCODED_SECRET => run_check_no_hardcoded_secret(&skill.id, &added_lines),
            CHECK_TEST_EVIDENCE => run_check_test_evidence(
                &skill.id,
                &added_lines,
                options.require_test_evidence,
            ),
            _ => continue,
        };
        compliance_checks.push(result);
    }

    let has_failed = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::Failed);
    let has_missing_tests = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::NeedsTestEvidence);
    let has_passed_check = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::Passed);

    let (verdict, exit_code) = if has_failed {
        (VerifyVerdict::Blocked, 1)
    } else if has_missing_tests || options.loaded_receipt.is_empty() || !has_passed_check {
        (VerifyVerdict::AdvisoryOnly, 0)
    } else {
        (VerifyVerdict::Verified, 0)
    };

    SkillVerifyReport {
        workspace: workspace_label.to_string(),
        task_kind: resolution.task_kind,
        detected_stacks: resolution.detected_stacks.clone(),
        resolved_skills,
        loaded_receipt: options.loaded_receipt.clone(),
        compliance_checks,
        advisory_only,
        verdict,
        exit_code,
    }
}

fn collect_workspace_git_diff(
    workspace_root: &Path,
    base_ref: Option<&str>,
) -> Result<String, SkillBundleError> {
    let mut cmd = Command::new("git");
    cmd.current_dir(workspace_root)
        .args(["diff", "--unified=0", "--no-color"]);
    if let Some(base) = base_ref.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.arg(base);
    } else {
        cmd.arg("HEAD");
    }
    let output = cmd.output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    if base_ref.is_none() {
        let fallback = Command::new("git")
            .current_dir(workspace_root)
            .args(["diff", "--unified=0", "--no-color"])
            .output()?;
        if fallback.status.success() {
            return Ok(String::from_utf8_lossy(&fallback.stdout).into_owned());
        }
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(SkillBundleError::rejected(
        "git_diff_failed",
        format!(
            "Failed to compute git diff in {}: {stderr}",
            workspace_root.display()
        ),
    ))
}

/// Resolves stack-matched skills for `workspace_root` and runs deterministic static checks on its git diff.
pub fn verify_workspace_diff(
    workspace_root: &Path,
    task_kind: AutoSkillTaskKind,
    base_ref: Option<&str>,
    query_hint: Option<&str>,
    options: &VerifyOptions,
) -> Result<SkillVerifyReport, SkillBundleError> {
    let meta = fs::symlink_metadata(workspace_root)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(SkillBundleError::rejected(
            "invalid_workspace",
            format!(
                "Workspace must be a non-symlink directory: {}",
                workspace_root.display()
            ),
        ));
    }
    let max_skills = options.max_skills.unwrap_or(DEFAULT_MAX_AUTO_SKILLS);
    let resolution = resolve_auto_skills(workspace_root, task_kind, query_hint, max_skills)?;
    let diff_text = collect_workspace_git_diff(workspace_root, base_ref)?;
    Ok(verify_diff_text(
        &workspace_root.display().to_string(),
        &resolution,
        &diff_text,
        options,
    ))
}
