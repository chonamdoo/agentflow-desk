use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use af_redact::{SecretKind, scan_secret_spans};
use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::auto_resolve::{
    AutoSkillResolution, AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, ResolvedAutoSkill,
    WorkspaceStack, resolve_auto_skills,
};
use crate::fs_no_follow::read_regular_file_no_follow;
use crate::registry::reviewed_releases;
use crate::tree::sha256_lower_hex;

pub mod low_value_tests;

/// Check ID for lint and type suppression directives (`coding-and-review-principles`, `comment-authoring-discipline`).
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
pub const CHECK_TEST_EXECUTION: &str = "test_execution_evidence";
/// Check ID rejecting low-value test antipatterns (source-file `include_str!`, constant self-mirrors).
pub const CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN: &str = "no_low_value_test_antipattern";
/// Check ID verifying that host/MCP loaded-skill receipts were recorded and match immutable bundle digests.
pub const CHECK_LOADED_RECEIPT: &str = "loaded_receipt_present";
/// Check ID verifying that all untracked workspace source files were scanned without cap truncation or read failures.
pub const CHECK_UNTRACKED_SCAN_COMPLETE: &str = "untracked_scan_complete";

const MAX_UNTRACKED_FILES: usize = 256;
const MAX_UNTRACKED_FILE_BYTES: u64 = 256 * 1024;

/// Outcome status of one deterministic compliance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    NeedsTestEvidence,
    AdvisoryOnly,
    Disabled,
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
        let bare_hex = skill
            .sha256
            .strip_prefix("sha256:")
            .unwrap_or(skill.sha256.as_str());
        Self {
            slug: skill.id.clone(),
            version: skill.version.clone(),
            sha256: bare_hex.to_string(),
            pinned_ref: skill.pinned_ref(),
            source: source.to_string(),
        }
    }

    /// Parses a `<slug>@sha256:<hex>` (or `<slug>@<hex>`) pin string into a receipt entry.
    pub fn parse_pin(raw: &str, source: &str) -> Option<Self> {
        let (slug, digest_raw) = raw.trim().split_once('@')?;
        let slug = slug.trim();
        let digest = digest_raw
            .trim()
            .strip_prefix("sha256:")
            .unwrap_or(digest_raw.trim());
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestDiffStatus {
    NoProdChanges,
    TestFileChanged,
    NoTestFileChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestExecutionStatus {
    Missing,
    Passed,
    Failed,
    ZeroTests,
    FilterMismatch,
    InputMismatch,
    InvalidRecord,
}

impl TestExecutionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::ZeroTests => "zero_tests",
            Self::FilterMismatch => "filter_mismatch",
            Self::InputMismatch => "input_mismatch",
            Self::InvalidRecord => "invalid_record",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestExecutionEvidence {
    #[serde(default)]
    pub executed: bool,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub passed_count: Option<u64>,
    #[serde(default)]
    pub failed_count: Option<u64>,
    #[serde(default)]
    pub skipped_count: Option<u64>,
    #[serde(default)]
    pub filter_matched: Option<bool>,
    #[serde(default)]
    pub input_digest: Option<String>,
    #[serde(default)]
    pub pre_fix_exit_code: Option<i32>,
    #[serde(default)]
    pub pre_fix_failed_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestEvidenceSummary {
    pub diff_status: TestDiffStatus,
    pub execution_status: TestExecutionStatus,
    pub executed: bool,
    pub exit_code: Option<i32>,
    pub passed_count: Option<u64>,
    pub failed_count: Option<u64>,
    pub skipped_count: Option<u64>,
    pub filter_matched: Option<bool>,
    pub input_digest: String,
    pub input_matched: Option<bool>,
    pub defect_reproduced_before_fix: bool,
    pub execution_verified: bool,
    pub self_reported: bool,
    pub file_change_only: bool,
    pub touched_prod_files: Vec<String>,
    pub touched_test_files: Vec<String>,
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
    pub test_evidence: TestEvidenceSummary,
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
    pub test_execution: Option<TestExecutionEvidence>,
    pub max_skills: Option<usize>,
}

#[derive(Debug, Clone)]
struct AddedDiffLine {
    path: String,
    line_number: usize,
    content: String,
}

fn parse_range_spec(spec: &str) -> Option<(usize, usize)> {
    if let Some((start, count)) = spec.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((spec.parse().ok()?, 1))
    }
}

fn parse_hunk_header(header: &str) -> Option<(usize, usize, usize)> {
    let inner = header.strip_prefix("@@ ")?;
    let end_idx = inner.find(" @@")?;
    let mut parts = inner[..end_idx].split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (_, old_count) = parse_range_spec(old_part)?;
    let (new_start, new_count) = parse_range_spec(new_part)?;
    Some((old_count, new_start, new_count))
}

fn unquote_git_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        let bytes = inner.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 1;
                match bytes[i] {
                    b'"' => {
                        out.push(b'"');
                        i += 1;
                    }
                    b'\\' => {
                        out.push(b'\\');
                        i += 1;
                    }
                    b't' => {
                        out.push(b'\t');
                        i += 1;
                    }
                    b'n' => {
                        out.push(b'\n');
                        i += 1;
                    }
                    b'r' => {
                        out.push(b'\r');
                        i += 1;
                    }
                    b'b' => {
                        out.push(0x08);
                        i += 1;
                    }
                    b'f' => {
                        out.push(0x0c);
                        i += 1;
                    }
                    b'a' => {
                        out.push(0x07);
                        i += 1;
                    }
                    b'v' => {
                        out.push(0x0b);
                        i += 1;
                    }
                    b'0'..=b'7' => {
                        let mut val: u16 = 0;
                        let mut digits = 0usize;
                        while i < bytes.len() && digits < 3 && (b'0'..=b'7').contains(&bytes[i]) {
                            val = (val << 3) | u16::from(bytes[i] - b'0');
                            i += 1;
                            digits += 1;
                        }
                        out.push((val & 0xff) as u8);
                    }
                    other => {
                        out.push(b'\\');
                        out.push(other);
                        i += 1;
                    }
                }
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    } else {
        trimmed.to_string()
    };
    unquoted
        .strip_prefix("b/")
        .unwrap_or(unquoted.as_str())
        .to_string()
}

fn parse_unified_diff_added_lines(diff_text: &str) -> Vec<AddedDiffLine> {
    let mut out = Vec::new();
    let mut current_path: Option<String> = None;
    let mut next_line_no = 0usize;
    let mut remaining_old = 0usize;
    let mut remaining_new = 0usize;

    for raw_line in diff_text.lines() {
        let in_hunk = remaining_old > 0 || remaining_new > 0;
        if !in_hunk {
            if let Some(rest) = raw_line.strip_prefix("+++ ") {
                let trimmed = rest.trim();
                if trimmed == "/dev/null" {
                    current_path = None;
                } else {
                    current_path = Some(unquote_git_path(trimmed));
                }
                continue;
            }
            if raw_line.starts_with("@@ ") {
                if let Some((old_count, new_start, new_count)) = parse_hunk_header(raw_line) {
                    remaining_old = old_count;
                    remaining_new = new_count;
                    next_line_no = new_start;
                }
                continue;
            }
            continue;
        }

        if raw_line.starts_with("\\ No newline at end of file") {
            continue;
        }
        if let Some(added) = raw_line.strip_prefix('+') {
            if remaining_new > 0 {
                if let Some(ref path) = current_path {
                    out.push(AddedDiffLine {
                        path: path.clone(),
                        line_number: next_line_no.max(1),
                        content: added.to_string(),
                    });
                }
                next_line_no = next_line_no.saturating_add(1);
                remaining_new -= 1;
            }
        } else if raw_line.starts_with('-') {
            remaining_old = remaining_old.saturating_sub(1);
        } else if raw_line.starts_with(' ') {
            remaining_old = remaining_old.saturating_sub(1);
            remaining_new = remaining_new.saturating_sub(1);
            next_line_no = next_line_no.saturating_add(1);
        } else {
            remaining_old = 0;
            remaining_new = 0;
            if let Some(rest) = raw_line.strip_prefix("+++ ") {
                let trimmed = rest.trim();
                current_path = (trimmed != "/dev/null").then(|| unquote_git_path(trimmed));
            } else if raw_line.starts_with("@@ ")
                && let Some((old_count, new_start, new_count)) = parse_hunk_header(raw_line)
            {
                remaining_old = old_count;
                remaining_new = new_count;
                next_line_no = new_start;
            }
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
    if lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("/test/")
        || lower.starts_with("test/")
        || lower.contains("/androidtest/")
        || lower.contains("/__tests__/")
    {
        return true;
    }
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let lower_stem = stem.to_ascii_lowercase();
    if lower_stem.ends_with("_test")
        || lower_stem.ends_with(".test")
        || lower_stem.ends_with(".spec")
        || lower_stem.starts_with("test_")
    {
        return true;
    }
    stem.ends_with("Test") || stem.ends_with("Tests") || stem.ends_with("Spec")
}

fn is_gradle_build_script(path: &str) -> bool {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    file_name == "build.gradle.kts" || file_name == "settings.gradle.kts"
}

fn split_code_and_comments(line: &str, hash_comment: bool) -> (String, String) {
    let bytes = line.as_bytes();
    let mut code = String::with_capacity(line.len());
    let mut comment = String::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if !hash_comment && b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            comment.push_str(&line[i..]);
            break;
        }
        if !hash_comment && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let rest = &line[i..];
            if let Some(end_rel) = rest[2..].find("*/") {
                let end = i + 2 + end_rel + 2;
                comment.push_str(&line[i..end]);
                comment.push(' ');
                i = end;
                continue;
            }
            comment.push_str(rest);
            break;
        }
        if hash_comment && b == b'#' {
            comment.push_str(&line[i..]);
            break;
        }
        if b == b'r'
            && !hash_comment
            && matches!(bytes.get(i + 1), Some(b'#' | b'"'))
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            let mut hashes = 0usize;
            let mut j = i + 1;
            while bytes.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                j += 1;
                let mut closed = false;
                while j < bytes.len() {
                    if bytes[j] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes && bytes.get(j + 1 + matched) == Some(&b'#') {
                            matched += 1;
                        }
                        if matched == hashes {
                            j += 1 + hashes;
                            closed = true;
                            break;
                        }
                    }
                    j += 1;
                }
                code.push(' ');
                if closed {
                    i = j;
                    continue;
                }
                break;
            }
        }
        if b == b'"' || b == b'`' || (hash_comment && b == b'\'') {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            code.push(' ');
            continue;
        }
        if !hash_comment
            && b == b'\''
            && let Some(next_ch) = line[i..].chars().nth(1)
        {
            let mut end = i + 1 + next_ch.len_utf8();
            if next_ch == '\\'
                && let Some(esc) = line[end..].chars().next()
            {
                end += esc.len_utf8();
            }
            if bytes.get(end) == Some(&b'\'') {
                code.push(' ');
                i = end + 1;
                continue;
            }
        }
        if let Some(ch) = line[i..].chars().next() {
            code.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    (code, comment)
}

fn find_rust_attr_suppression(code: &str) -> Option<&'static str> {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    for (needle, label) in [
        ("#![allow(", "#![allow("),
        ("#[allow(", "#[allow("),
        ("#![expect(", "#![expect("),
        ("#[expect(", "#[expect("),
    ] {
        if compact.contains(needle) {
            return Some(label);
        }
    }
    for prefix in ["#![cfg_attr(", "#[cfg_attr("] {
        let mut rest = compact.as_str();
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let end = after.find(']').unwrap_or(after.len());
            let body = &after[..end];
            if body.contains(",allow(") || body.contains(",expect(") {
                return Some("#[cfg_attr(..., allow/expect(...))]");
            }
            rest = &after[end..];
        }
    }
    None
}

fn find_lint_suppression_in_line(path: &str, content: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str())?;
    match ext {
        "rs" => {
            let (code, _) = split_code_and_comments(content, false);
            find_rust_attr_suppression(&code)
        }
        "kt" | "kts" => {
            let (code, _) = split_code_and_comments(content, false);
            let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
            for (needle, label) in [
                ("@file:Suppress", "@file:Suppress"),
                ("@SuppressWarnings", "@SuppressWarnings"),
                ("@Suppress", "@Suppress"),
            ] {
                if compact.contains(needle) {
                    return Some(label);
                }
            }
            None
        }
        "ts" | "tsx" | "js" | "jsx" => {
            let (_, comment) = split_code_and_comments(content, false);
            for marker in [
                "@ts-ignore",
                "@ts-expect-error",
                "@ts-nocheck",
                "eslint-disable",
                "biome-ignore",
            ] {
                if comment.contains(marker) {
                    return Some(marker);
                }
            }
            None
        }
        "py" => {
            let (_, comment) = split_code_and_comments(content, true);
            let lower = comment.to_ascii_lowercase();
            let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
            for (needle, label) in [
                ("#noqa", "# noqa"),
                ("#type:ignore", "# type: ignore"),
                ("#pyright:ignore", "# pyright: ignore"),
                ("#pyre-ignore", "# pyre-ignore"),
            ] {
                if compact.contains(needle) {
                    return Some(label);
                }
            }
            None
        }
        "dart" => {
            let (_, comment) = split_code_and_comments(content, false);
            let compact: String = comment.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.contains("//ignore_for_file:") {
                return Some("// ignore_for_file:");
            }
            if compact.contains("//ignore:") {
                return Some("// ignore:");
            }
            None
        }
        _ => None,
    }
}

fn has_explicit_ts_any(code: &str) -> bool {
    if code.contains(" as any") || code.contains(" as any;") || code.contains(" as any)") {
        return true;
    }
    let bytes = code.as_bytes();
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

fn find_hardcoded_secret_marker(content: &str) -> Option<&'static str> {
    scan_secret_spans(content)
        .spans
        .into_iter()
        .find_map(|span| match span.kind {
            SecretKind::PemBlock
            | SecretKind::ApiKeyPrefix
            | SecretKind::Jwt
            | SecretKind::BearerToken
            | SecretKind::NetrcCredential => Some(span.kind.reason()),
            _ => None,
        })
}

fn run_check_no_lint_suppression(
    skill_slug: &str,
    lines: &[AddedDiffLine],
) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    for line in lines {
        if !is_source_code_path(&line.path) {
            continue;
        }
        if let Some(marker) = find_lint_suppression_in_line(&line.path, &line.content) {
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
        skill_slug: skill_slug.to_string(),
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
        let (code, _) = split_code_and_comments(&line.content, false);
        if code.contains("GlobalScope.launch") || code.contains("GlobalScope.async") {
            evidence.push(format!(
                "{}:{}: GlobalScope coroutine launch",
                line.path, line.line_number
            ));
        }
        if code.contains("runBlocking(") || code.contains("runBlocking {") {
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
        let (code, _) = split_code_and_comments(&line.content, false);
        if has_explicit_ts_any(&code) {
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
        let (_, comment) = split_code_and_comments(&line.content, false);
        let compact: String = comment.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains("//ignore:") || compact.contains("//ignore_for_file:") {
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
        let (code, _) = split_code_and_comments(&line.content, true);
        if code.trim() == "except:" {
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

fn line_contains_inline_test_marker(path: &str, content: &str) -> bool {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    let (code, _) = split_code_and_comments(content, ext == Some("py"));
    let trimmed = code.trim();
    match ext {
        Some("rs") => trimmed.starts_with("#[test]") || trimmed.starts_with("#[tokio::test"),
        Some("kt" | "kts") => trimmed.starts_with("@Test"),
        Some("py") => trimmed.starts_with("def test_"),
        _ => false,
    }
}

fn normalize_sha256_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let bare = trimmed.strip_prefix("sha256:").unwrap_or(trimmed);
    if bare.len() != 64 || !bare.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(bare.to_ascii_lowercase())
}

fn compute_input_digest_hex(
    diff_text: &str,
    touched_prod: &BTreeSet<String>,
    touched_test: &BTreeSet<String>,
    workspace_root: Option<&Path>,
) -> String {
    let diff_hex = sha256_lower_hex(diff_text.as_bytes());
    let Some(root) = workspace_root else {
        return diff_hex;
    };
    let mut material = format!("diff:{diff_hex}\n");
    for rel in touched_prod.union(touched_test) {
        let file_digest = match read_regular_file_no_follow(root, rel, MAX_UNTRACKED_FILE_BYTES) {
            Ok(bytes) => sha256_lower_hex(&bytes),
            Err(_) => "unavailable".to_string(),
        };
        material.push_str("file:");
        material.push_str(rel);
        material.push(':');
        material.push_str(&file_digest);
        material.push('\n');
    }
    sha256_lower_hex(material.as_bytes())
}

fn collect_test_evidence_summary(
    lines: &[AddedDiffLine],
    diff_text: &str,
    evidence: Option<&TestExecutionEvidence>,
    workspace_root: Option<&Path>,
) -> TestEvidenceSummary {
    let mut touched_prod = BTreeSet::new();
    let mut touched_test = BTreeSet::new();

    for line in lines {
        if !is_source_code_path(&line.path) {
            continue;
        }
        if is_test_path(&line.path) || line_contains_inline_test_marker(&line.path, &line.content) {
            touched_test.insert(line.path.clone());
        } else {
            touched_prod.insert(line.path.clone());
        }
    }

    let diff_status = if touched_prod.is_empty() {
        TestDiffStatus::NoProdChanges
    } else if !touched_test.is_empty() {
        TestDiffStatus::TestFileChanged
    } else {
        TestDiffStatus::NoTestFileChange
    };

    let expected_bare =
        compute_input_digest_hex(diff_text, &touched_prod, &touched_test, workspace_root);
    let input_digest = format!("sha256:{expected_bare}");
    let self_reported = evidence.is_some();

    let (
        execution_status,
        executed,
        exit_code,
        passed_count,
        failed_count,
        skipped_count,
        filter_matched,
        input_matched,
        defect_reproduced_before_fix,
    ) = match evidence {
        None => (
            TestExecutionStatus::Missing,
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
        ),
        Some(ev) if !ev.executed => {
            let has_results = ev.exit_code.is_some()
                || ev.passed_count.is_some()
                || ev.failed_count.is_some()
                || ev.skipped_count.is_some()
                || ev.filter_matched.is_some()
                || ev.pre_fix_exit_code.is_some()
                || ev.pre_fix_failed_count.is_some();
            let status = if has_results {
                TestExecutionStatus::InvalidRecord
            } else {
                TestExecutionStatus::Missing
            };
            (
                status,
                false,
                ev.exit_code,
                ev.passed_count,
                ev.failed_count,
                ev.skipped_count,
                ev.filter_matched,
                None,
                false,
            )
        }
        Some(ev) => {
            let matched = ev
                .input_digest
                .as_deref()
                .and_then(normalize_sha256_hex)
                .is_some_and(|got| got == expected_bare);
            if !matched {
                (
                    TestExecutionStatus::InputMismatch,
                    true,
                    ev.exit_code,
                    ev.passed_count,
                    ev.failed_count,
                    ev.skipped_count,
                    ev.filter_matched,
                    Some(false),
                    false,
                )
            } else {
                let reproduced = matches!(ev.pre_fix_exit_code, Some(code) if code != 0)
                    && ev.pre_fix_failed_count.is_some_and(|n| n > 0);
                let status = if ev.filter_matched == Some(false) {
                    TestExecutionStatus::FilterMismatch
                } else if ev.exit_code.is_none() {
                    TestExecutionStatus::InvalidRecord
                } else if ev.exit_code != Some(0) || ev.failed_count.unwrap_or(0) > 0 {
                    TestExecutionStatus::Failed
                } else if ev.passed_count == Some(0) {
                    TestExecutionStatus::ZeroTests
                } else if ev.passed_count.is_none()
                    || ev.failed_count.is_none()
                    || ev.filter_matched != Some(true)
                {
                    TestExecutionStatus::InvalidRecord
                } else {
                    TestExecutionStatus::Passed
                };
                (
                    status,
                    true,
                    ev.exit_code,
                    ev.passed_count,
                    ev.failed_count,
                    ev.skipped_count,
                    ev.filter_matched,
                    Some(true),
                    reproduced,
                )
            }
        }
    };

    let execution_verified = execution_status == TestExecutionStatus::Passed;
    let file_change_only = diff_status == TestDiffStatus::TestFileChanged
        && execution_status == TestExecutionStatus::Missing;

    TestEvidenceSummary {
        diff_status,
        execution_status,
        executed,
        exit_code,
        passed_count,
        failed_count,
        skipped_count,
        filter_matched,
        input_digest,
        input_matched,
        defect_reproduced_before_fix,
        execution_verified,
        self_reported,
        file_change_only,
        touched_prod_files: touched_prod.into_iter().collect(),
        touched_test_files: touched_test.into_iter().collect(),
    }
}

fn run_check_test_evidence(
    skill_slug: &str,
    summary: &TestEvidenceSummary,
    require_test_evidence: bool,
) -> SkillComplianceCheck {
    match summary.diff_status {
        TestDiffStatus::NoProdChanges => SkillComplianceCheck {
            skill_slug: skill_slug.to_string(),
            check_id: CHECK_TEST_EVIDENCE.to_string(),
            status: CheckStatus::Passed,
            evidence: vec![
                "no_prod_source_changes: no production source files modified".to_string(),
            ],
        },
        TestDiffStatus::TestFileChanged => {
            let note = if summary.execution_verified {
                let source = if summary.self_reported {
                    "caller-reported, not runner-verified"
                } else {
                    "runner-verified"
                };
                format!(
                    "diff_and_execution: test file or inline marker changed and execution passed ({source}, passed={}, input={})",
                    summary.passed_count.unwrap_or(0),
                    summary.input_digest
                )
            } else if summary.execution_status == TestExecutionStatus::Missing {
                "diff_only: test file or inline marker changed; test execution not observed"
                    .to_string()
            } else {
                format!(
                    "diff_only: test file or inline marker changed; execution evidence did not pass ({})",
                    summary.execution_status.as_str()
                )
            };
            SkillComplianceCheck {
                skill_slug: skill_slug.to_string(),
                check_id: CHECK_TEST_EVIDENCE.to_string(),
                status: CheckStatus::Passed,
                evidence: vec![note],
            }
        }
        TestDiffStatus::NoTestFileChange => {
            if summary.execution_verified && summary.defect_reproduced_before_fix {
                return SkillComplianceCheck {
                    skill_slug: skill_slug.to_string(),
                    check_id: CHECK_TEST_EVIDENCE.to_string(),
                    status: CheckStatus::Passed,
                    evidence: vec![format!(
                        "existing_tests_reproduced_and_passed: no new test file required ({}, passed={}, input={})",
                        if summary.self_reported {
                            "caller-reported, not runner-verified"
                        } else {
                            "runner-verified"
                        },
                        summary.passed_count.unwrap_or(0),
                        summary.input_digest
                    )],
                };
            }
            let evidence: Vec<String> = summary
                .touched_prod_files
                .iter()
                .map(|p| {
                    format!(
                        "{p}: production source changed without test diff or pre-fix defect reproduction execution evidence"
                    )
                })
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
    }
}

fn run_check_test_execution(
    skill_slug: &str,
    summary: &TestEvidenceSummary,
) -> SkillComplianceCheck {
    let (status, note) = match summary.execution_status {
        TestExecutionStatus::Missing => {
            let msg = if summary.diff_status == TestDiffStatus::NoProdChanges {
                "test execution not observed; no production source files modified"
            } else {
                "test execution not observed; file changes alone do not verify runtime behavior"
            };
            (CheckStatus::AdvisoryOnly, msg.to_string())
        }
        TestExecutionStatus::Passed => {
            let (check_status, prefix) = if summary.self_reported {
                (CheckStatus::AdvisoryOnly, "caller_reported_unverified")
            } else {
                (CheckStatus::Passed, "executed")
            };
            let skipped = summary
                .skipped_count
                .map_or_else(|| "none".to_string(), |value| value.to_string());
            (
                check_status,
                format!(
                    "{prefix}: passed={}, failed={}, skipped={skipped}, exit_code=0, input={}",
                    summary.passed_count.unwrap_or(0),
                    summary.failed_count.unwrap_or(0),
                    summary.input_digest
                ),
            )
        }
        TestExecutionStatus::Failed => (
            CheckStatus::Failed,
            format!(
                "executed test run failed: exit_code={}, failed={}, input={}",
                summary
                    .exit_code
                    .map_or_else(|| "none".to_string(), |value| value.to_string()),
                summary
                    .failed_count
                    .map_or_else(|| "unknown".to_string(), |value| value.to_string()),
                summary.input_digest
            ),
        ),
        TestExecutionStatus::ZeroTests => (
            CheckStatus::Failed,
            format!(
                "executed test run reported 0 passed tests: input={}",
                summary.input_digest
            ),
        ),
        TestExecutionStatus::FilterMismatch => (
            CheckStatus::Failed,
            format!(
                "test filter did not match target tests: input={}",
                summary.input_digest
            ),
        ),
        TestExecutionStatus::InputMismatch => (
            CheckStatus::Failed,
            format!(
                "execution evidence input digest does not match current diff ({})",
                summary.input_digest
            ),
        ),
        TestExecutionStatus::InvalidRecord => (
            CheckStatus::Failed,
            "execution evidence record is incomplete or contradictory".to_string(),
        ),
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_TEST_EXECUTION.to_string(),
        status,
        evidence: vec![note],
    }
}

fn check_ids_for_skill(skill_id: &str) -> &'static [&'static str] {
    match skill_id {
        "coding-and-review-principles" => &[
            CHECK_NO_LINT_SUPPRESSION,
            CHECK_TEST_EVIDENCE,
            CHECK_TEST_EXECUTION,
            CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN,
        ],
        "code-review" => &[CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN],
        "android-clean-architecture"
        | "android-code-review"
        | "android-guides"
        | "android-clean-presentation-architecture"
        | "kotlin-backend-development-guide"
        | "kotlin-backend-hexagonal-architecture" => &[CHECK_KOTLIN_CONCURRENCY],
        "typescript-development-guide"
        | "react-development-guide"
        | "react-native-development-guide" => &[CHECK_TS_NO_EXPLICIT_ANY],
        "dart-development-guide" | "flutter-development-guide" => &[CHECK_DART_NO_IGNORE],
        "python-development-guide" | "python-api-clean-architecture" => {
            &[CHECK_PYTHON_NO_BARE_EXCEPT]
        }
        "security-audit" => &[CHECK_NO_HARDCODED_SECRET],
        _ => &[],
    }
}

fn is_discovery_only_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.contains("search_skills") || lower.starts_with("mcp_discovery:")
}

fn validate_loaded_receipts(
    resolution: &AutoSkillResolution,
    receipts: &[LoadedSkillReceiptEntry],
) -> (Vec<LoadedSkillReceiptEntry>, Vec<String>) {
    let mut expected_digests: BTreeMap<&str, &str> = BTreeMap::new();
    if let Ok(releases) = reviewed_releases() {
        for rel in releases {
            if !rel.release.revoked {
                expected_digests.insert(rel.id.as_str(), rel.release.tree.sha256.as_str());
            }
        }
    }
    let resolved_slugs: BTreeSet<&str> = resolution.skills.iter().map(|s| s.id.as_str()).collect();
    for skill in &resolution.skills {
        let bare = skill
            .sha256
            .strip_prefix("sha256:")
            .unwrap_or(skill.sha256.as_str());
        expected_digests.entry(skill.id.as_str()).or_insert(bare);
    }

    let mut valid_for_resolution = Vec::new();
    let mut errors = Vec::new();
    for entry in receipts {
        if is_discovery_only_source(&entry.source) {
            errors.push(format!(
                "{}: discovery-only receipt ({}) does not prove skill body was loaded",
                entry.pinned_ref, entry.source
            ));
            continue;
        }
        let provided = entry
            .sha256
            .strip_prefix("sha256:")
            .unwrap_or(entry.sha256.as_str());
        let Some(&expected) = expected_digests.get(entry.slug.as_str()) else {
            errors.push(format!(
                "{}: unknown or unverified skill slug '{}'",
                entry.pinned_ref, entry.slug
            ));
            continue;
        };
        if provided != expected {
            errors.push(format!(
                "{}: digest mismatch (expected sha256:{expected})",
                entry.pinned_ref
            ));
            continue;
        }
        if resolved_slugs.contains(entry.slug.as_str()) {
            valid_for_resolution.push(entry.clone());
        }
    }
    (valid_for_resolution, errors)
}

/// Evaluates deterministic compliance rules against unified diff text for a pre-resolved skill set.
pub fn verify_diff_text(
    workspace_label: &str,
    resolution: &AutoSkillResolution,
    diff_text: &str,
    options: &VerifyOptions,
) -> SkillVerifyReport {
    evaluate_diff(workspace_label, resolution, diff_text, options, None)
}

fn evaluate_diff(
    workspace_label: &str,
    resolution: &AutoSkillResolution,
    diff_text: &str,
    options: &VerifyOptions,
    workspace_root: Option<&Path>,
) -> SkillVerifyReport {
    let added_lines = parse_unified_diff_added_lines(diff_text);
    let test_evidence = collect_test_evidence_summary(
        &added_lines,
        diff_text,
        options.test_execution.as_ref(),
        workspace_root,
    );
    let mut executed_checks = BTreeSet::new();
    let mut compliance_checks = Vec::new();
    let mut advisory_only = Vec::new();
    let mut has_low_value_finding = false;
    let mut resolved_skills = Vec::with_capacity(resolution.skills.len());

    let (verified_receipts, receipt_errors) =
        validate_loaded_receipts(resolution, &options.loaded_receipt);

    if !receipt_errors.is_empty() {
        compliance_checks.push(SkillComplianceCheck {
            skill_slug: "host-receipt".to_string(),
            check_id: CHECK_LOADED_RECEIPT.to_string(),
            status: CheckStatus::Failed,
            evidence: receipt_errors,
        });
    } else if options.require_loaded_receipt && verified_receipts.is_empty() {
        compliance_checks.push(SkillComplianceCheck {
            skill_slug: "host-receipt".to_string(),
            check_id: CHECK_LOADED_RECEIPT.to_string(),
            status: CheckStatus::Failed,
            evidence: vec![
                "No verified host- or MCP-recorded slug@sha256 loadedReceipt matched resolved skills"
                    .to_string(),
            ],
        });
    }

    for skill in &resolution.skills {
        resolved_skills.push(skill.id.clone());
        let check_ids = check_ids_for_skill(&skill.id);
        if check_ids.is_empty() {
            advisory_only.push(skill.id.clone());
            continue;
        }

        for &check_id in check_ids {
            if !executed_checks.insert(check_id) {
                continue;
            }

            if options.disabled_checks.contains(check_id) {
                compliance_checks.push(SkillComplianceCheck {
                    skill_slug: skill.id.clone(),
                    check_id: check_id.to_string(),
                    status: CheckStatus::Disabled,
                    evidence: vec!["Check explicitly disabled by caller options".to_string()],
                });
                continue;
            }

            let result = match check_id {
                CHECK_NO_LINT_SUPPRESSION => run_check_no_lint_suppression(&skill.id, &added_lines),
                CHECK_KOTLIN_CONCURRENCY => run_check_kotlin_concurrency(&skill.id, &added_lines),
                CHECK_TS_NO_EXPLICIT_ANY => run_check_ts_no_explicit_any(&skill.id, &added_lines),
                CHECK_DART_NO_IGNORE => run_check_dart_no_ignore(&skill.id, &added_lines),
                CHECK_PYTHON_NO_BARE_EXCEPT => {
                    run_check_python_no_bare_except(&skill.id, &added_lines)
                }
                CHECK_NO_HARDCODED_SECRET => run_check_no_hardcoded_secret(&skill.id, &added_lines),
                CHECK_TEST_EVIDENCE => {
                    run_check_test_evidence(&skill.id, &test_evidence, options.require_test_evidence)
                }
                CHECK_TEST_EXECUTION => run_check_test_execution(&skill.id, &test_evidence),
                CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN => {
                    let (check, found) =
                        low_value_tests::run_check(&skill.id, &added_lines, workspace_root);
                    has_low_value_finding |= found;
                    check
                }
                _ => continue,
            };
            compliance_checks.push(result);
        }
    }

    if options.test_execution.is_some() && executed_checks.insert(CHECK_TEST_EXECUTION) {
        if options.disabled_checks.contains(CHECK_TEST_EXECUTION) {
            compliance_checks.push(SkillComplianceCheck {
                skill_slug: "test-execution".to_string(),
                check_id: CHECK_TEST_EXECUTION.to_string(),
                status: CheckStatus::Disabled,
                evidence: vec!["Check explicitly disabled by caller options".to_string()],
            });
        } else {
            compliance_checks.push(run_check_test_execution("test-execution", &test_evidence));
        }
    }

    let has_failed = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::Failed);
    let has_missing_tests = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::NeedsTestEvidence);
    let has_disabled_check = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::Disabled);
    let has_passed_check = compliance_checks
        .iter()
        .any(|c| c.status == CheckStatus::Passed);

    let (verdict, exit_code) = if has_failed {
        (VerifyVerdict::Blocked, 1)
    } else if has_missing_tests
        || has_low_value_finding
        || has_disabled_check
        || verified_receipts.is_empty()
        || !has_passed_check
    {
        (VerifyVerdict::AdvisoryOnly, 0)
    } else {
        (VerifyVerdict::Verified, 0)
    };

    SkillVerifyReport {
        workspace: workspace_label.to_string(),
        task_kind: resolution.task_kind,
        detected_stacks: resolution.detected_stacks.clone(),
        resolved_skills,
        loaded_receipt: verified_receipts,
        compliance_checks,
        advisory_only,
        test_evidence,
        verdict,
        exit_code,
    }
}

/// Validates a caller-supplied git base revision string against flag injection and control characters.
pub fn validate_git_base_ref(raw: &str) -> Result<&str, SkillBundleError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains('\0')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
        return Err(SkillBundleError::rejected(
            "invalid_base_ref",
            format!("Invalid git base ref '{trimmed}': must not be empty or start with '-'"),
        ));
    }
    Ok(trimmed)
}

struct UntrackedDiffCollection {
    synthetic_diff: String,
    skipped_evidence: Vec<String>,
}

fn raw_path_looks_like_source_code(raw: &[u8]) -> bool {
    [
        b".rs".as_slice(),
        b".kt",
        b".kts",
        b".ts",
        b".tsx",
        b".js",
        b".jsx",
        b".swift",
        b".py",
        b".dart",
    ]
    .iter()
    .any(|ext| raw.ends_with(ext))
}

fn collect_untracked_workspace_diffs(workspace_root: &Path) -> UntrackedDiffCollection {
    let mut skipped_evidence = Vec::new();
    let out = match Command::new("git")
        .current_dir(workspace_root)
        .args([
            "-c",
            "core.quotepath=off",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            skipped_evidence.push(format!("git ls-files --others failed: {err}"));
            return UntrackedDiffCollection {
                synthetic_diff: String::new(),
                skipped_evidence,
            };
        }
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        skipped_evidence.push(format!("git ls-files --others exited non-zero: {stderr}"));
        return UntrackedDiffCollection {
            synthetic_diff: String::new(),
            skipped_evidence,
        };
    }

    let mut source_paths: Vec<String> = Vec::new();
    for slice in out.stdout.split(|&b| b == 0).filter(|s| !s.is_empty()) {
        match std::str::from_utf8(slice) {
            Ok(rel) => {
                if is_source_code_path(rel) {
                    source_paths.push(rel.to_string());
                }
            }
            Err(_) => {
                if raw_path_looks_like_source_code(slice) {
                    skipped_evidence.push(format!(
                        "{}: untracked source path is not valid UTF-8",
                        String::from_utf8_lossy(slice)
                    ));
                }
            }
        }
    }
    source_paths.sort();

    if source_paths.len() > MAX_UNTRACKED_FILES {
        skipped_evidence.push(format!(
            "{} untracked source files exceeded scan cap of {MAX_UNTRACKED_FILES}",
            source_paths.len()
        ));
    }

    let mut synthetic_diff = String::new();
    for rel in source_paths.into_iter().take(MAX_UNTRACKED_FILES) {
        let bytes =
            match read_regular_file_no_follow(workspace_root, &rel, MAX_UNTRACKED_FILE_BYTES) {
                Ok(bytes) => bytes,
                Err(err) => {
                    skipped_evidence.push(format!(
                        "{rel}: untracked source file could not be scanned ({err})"
                    ));
                    continue;
                }
            };
        if bytes.contains(&0) {
            skipped_evidence.push(format!(
                "{rel}: untracked source file contains NUL bytes and could not be scanned"
            ));
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            skipped_evidence.push(format!(
                "{rel}: untracked source file is not valid UTF-8 and could not be scanned"
            ));
            continue;
        };
        let line_count = text.lines().count();
        if line_count == 0 {
            continue;
        }
        synthetic_diff.push_str(&format!("+++ b/{rel}\n@@ -0,0 +1,{line_count} @@\n"));
        for line in text.lines() {
            synthetic_diff.push('+');
            synthetic_diff.push_str(line);
            synthetic_diff.push('\n');
        }
    }
    UntrackedDiffCollection {
        synthetic_diff,
        skipped_evidence,
    }
}

fn collect_workspace_git_diff(
    workspace_root: &Path,
    base_ref: Option<&str>,
) -> Result<(String, Vec<String>), SkillBundleError> {
    let validated_base = match base_ref {
        Some(raw) => Some(validate_git_base_ref(raw)?),
        None => None,
    };

    let mut cmd = Command::new("git");
    cmd.current_dir(workspace_root).args([
        "-c",
        "core.quotepath=off",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--unified=0",
        "--no-color",
        "--end-of-options",
    ]);
    if let Some(base) = validated_base {
        cmd.arg(base);
    } else {
        cmd.arg("HEAD");
    }
    cmd.arg("--");

    let output = cmd.output()?;
    let mut tracked_diff = if output.status.success() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else if validated_base.is_none() {
        let fallback = Command::new("git")
            .current_dir(workspace_root)
            .args([
                "-c",
                "core.quotepath=off",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--unified=0",
                "--no-color",
                "--",
            ])
            .output()?;
        if fallback.status.success() {
            String::from_utf8_lossy(&fallback.stdout).into_owned()
        } else {
            let fallback_stderr = String::from_utf8_lossy(&fallback.stderr).trim().to_string();
            let stderr = if fallback_stderr.is_empty() {
                String::from_utf8_lossy(&output.stderr).trim().to_string()
            } else {
                fallback_stderr
            };
            return Err(SkillBundleError::rejected(
                "git_diff_failed",
                format!(
                    "Failed to compute git diff in {}: {stderr}",
                    workspace_root.display()
                ),
            ));
        }
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SkillBundleError::rejected(
            "git_diff_failed",
            format!(
                "Failed to compute git diff in {}: {stderr}",
                workspace_root.display()
            ),
        ));
    };

    let untracked = collect_untracked_workspace_diffs(workspace_root);
    if !untracked.synthetic_diff.is_empty() {
        if !tracked_diff.is_empty() && !tracked_diff.ends_with('\n') {
            tracked_diff.push('\n');
        }
        tracked_diff.push_str(&untracked.synthetic_diff);
    }
    Ok((tracked_diff, untracked.skipped_evidence))
}

/// Resolves stack-matched skills for `workspace_root` and runs deterministic static checks on its tracked and untracked git diff.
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
    let (diff_text, untracked_skipped) = collect_workspace_git_diff(workspace_root, base_ref)?;
    let mut report = evaluate_diff(
        &workspace_root.display().to_string(),
        &resolution,
        &diff_text,
        options,
        Some(workspace_root),
    );
    if !untracked_skipped.is_empty() {
        if options
            .disabled_checks
            .contains(CHECK_UNTRACKED_SCAN_COMPLETE)
        {
            report.compliance_checks.push(SkillComplianceCheck {
                skill_slug: "workspace-diff".to_string(),
                check_id: CHECK_UNTRACKED_SCAN_COMPLETE.to_string(),
                status: CheckStatus::Disabled,
                evidence: untracked_skipped,
            });
            if report.verdict == VerifyVerdict::Verified {
                report.verdict = VerifyVerdict::AdvisoryOnly;
            }
        } else {
            report.compliance_checks.push(SkillComplianceCheck {
                skill_slug: "workspace-diff".to_string(),
                check_id: CHECK_UNTRACKED_SCAN_COMPLETE.to_string(),
                status: CheckStatus::Failed,
                evidence: untracked_skipped,
            });
            report.verdict = VerifyVerdict::Blocked;
            report.exit_code = 1;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::find_hardcoded_secret_marker;

    #[test]
    fn hardcoded_secret_marker_delegates_to_af_redact_for_stripe_github_aws_and_pem() {
        assert_eq!(
            find_hardcoded_secret_marker("const k = \"sk_live_51FakeStripeKey12345\";"),
            Some("api_token_prefix")
        );
        assert_eq!(
            find_hardcoded_secret_marker("const k = \"sk_test_51FakeStripeKey12345\";"),
            Some("api_token_prefix")
        );
        assert_eq!(
            find_hardcoded_secret_marker("const t = \"ghp_1234567890abcdef123456\";"),
            Some("api_token_prefix")
        );
        assert_eq!(
            find_hardcoded_secret_marker("const a = \"AKIAIOSFODNN7EXAMPLE\";"),
            Some("api_token_prefix")
        );
        assert_eq!(
            find_hardcoded_secret_marker("-----BEGIN RSA PRIVATE KEY-----"),
            Some("private_key_material")
        );
        assert_eq!(
            find_hardcoded_secret_marker("-----BEGIN PRIVATE KEY-----"),
            Some("private_key_material")
        );
        assert_eq!(
            find_hardcoded_secret_marker("-----BEGIN OPENSSH PRIVATE KEY-----"),
            Some("private_key_material")
        );
        assert_eq!(
            find_hardcoded_secret_marker("const api_key = process.env.API_KEY;"),
            None
        );
        assert_eq!(
            find_hardcoded_secret_marker("let token: String = load_token();"),
            None
        );
        assert_eq!(
            find_hardcoded_secret_marker("let short = \"sk_live_123456\";"),
            None
        );
    }
}
