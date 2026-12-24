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
/// Check ID rejecting low-value test antipatterns (source-file `include_str!`, constant self-mirrors, brittle count snapshots).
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
        if is_test_path(&line.path) || line_contains_inline_test_marker(&line.path, &line.content) {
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

fn is_upper_snake_const_ident(token: &str) -> bool {
    let trimmed = token.trim();
    let ident = trimmed.rsplit("::").next().unwrap_or(trimmed);
    if trimmed
        .split("::")
        .any(|seg| seg.is_empty() || !seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return false;
    }
    if ident.len() < 3 || !ident.contains('_') {
        return false;
    }
    let mut chars = ident.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn is_rust_string_literal_expr(token: &str) -> bool {
    let t = token.trim();
    let bytes = t.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"' {
        let mut i = 1usize;
        while i < bytes.len() - 1 {
            if bytes[i] == b'\\' {
                i += 2;
            } else if bytes[i] == b'"' {
                return false;
            } else {
                i += 1;
            }
        }
        return i == bytes.len() - 1;
    }
    if bytes.first() == Some(&b'r') {
        let mut j = 1usize;
        let mut hashes = 0usize;
        while bytes.get(j) == Some(&b'#') {
            hashes += 1;
            j += 1;
        }
        if bytes.get(j) == Some(&b'"') {
            let end_delim = format!("\"{}", "#".repeat(hashes));
            if let Some(rel_end) = t[j + 1..].find(&end_delim) {
                return j + 1 + rel_end + end_delim.len() == t.len();
            }
        }
    }
    false
}

fn is_fixture_path_literal(path_literal: &str) -> bool {
    let norm = path_literal.replace('\\', "/").to_ascii_lowercase();
    ["fixtures/", "testdata/", "golden/"]
        .iter()
        .any(|seg| norm.contains(seg))
}

fn is_rule_fixture_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    norm.starts_with(".agent-flow/checks/fixtures/")
        || norm.contains("/.agent-flow/checks/fixtures/")
}

fn match_rust_char_literal_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let quote_pos = if bytes.get(start) == Some(&b'\'') {
        start
    } else if bytes.get(start) == Some(&b'b')
        && bytes.get(start + 1) == Some(&b'\'')
        && (start == 0 || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'_'))
    {
        start + 1
    } else {
        return None;
    };
    let next = quote_pos + 1;
    let b = *bytes.get(next)?;
    if b == b'\'' || b == b'\n' {
        return None;
    }
    if b == b'\\' {
        let esc = *bytes.get(next + 1)?;
        if esc == b'x' {
            let h1 = *bytes.get(next + 2)?;
            let h2 = *bytes.get(next + 3)?;
            if h1.is_ascii_hexdigit()
                && h2.is_ascii_hexdigit()
                && bytes.get(next + 4) == Some(&b'\'')
            {
                return Some(next + 5);
            }
            return None;
        }
        if esc == b'u' && bytes.get(next + 2) == Some(&b'{') {
            let mut k = next + 3;
            let mut has_hex = false;
            while let Some(&c) = bytes.get(k) {
                if c == b'}' {
                    if has_hex && bytes.get(k + 1) == Some(&b'\'') {
                        return Some(k + 2);
                    }
                    return None;
                }
                if c.is_ascii_hexdigit() {
                    has_hex = true;
                } else if c != b'_' {
                    return None;
                }
                k += 1;
            }
            return None;
        }
        let ch = src[next + 1..].chars().next()?;
        let close = next + 1 + ch.len_utf8();
        if bytes.get(close) == Some(&b'\'') {
            return Some(close + 1);
        }
        return None;
    }
    let ch = src[next..].chars().next()?;
    let close = next + ch.len_utf8();
    if bytes.get(close) == Some(&b'\'') {
        Some(close + 1)
    } else {
        None
    }
}

fn strip_rust_comments_preserving_newlines(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            out.push_str("  ");
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                } else {
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    out.push(if ch == '\n' { '\n' } else { ' ' });
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        if let Some(end) = match_rust_char_literal_end(src, i) {
            out.push_str(&src[i..end]);
            i = end;
            continue;
        }
        if matches!(b, b'r' | b'b')
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let j_opt = if b == b'r' {
                Some(i + 1)
            } else if bytes.get(i + 1) == Some(&b'r') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(mut j) = j_opt {
                let mut hashes = 0usize;
                while bytes.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if bytes.get(j) == Some(&b'"') {
                    let end_delim = format!("\"{}", "#".repeat(hashes));
                    if let Some(rel_end) = src[j + 1..].find(&end_delim) {
                        let end = j + 1 + rel_end + end_delim.len();
                        out.push_str(&src[i..end]);
                        i = end;
                        continue;
                    }
                    out.push_str(&src[i..]);
                    break;
                }
            }
        }
        if b == b'"' {
            out.push('"');
            i += 1;
            while i < bytes.len() {
                let ch = src[i..].chars().next().unwrap_or('"');
                out.push(ch);
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let esc = src[i..].chars().next().unwrap_or(' ');
                    out.push(esc);
                    i += esc.len_utf8();
                } else if ch == '"' {
                    break;
                }
            }
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_rust_macro_calls<'a>(cleaned: &'a str, macro_name: &str) -> Vec<(usize, &'a str)> {
    let needle = format!("{macro_name}!(");
    let bytes = cleaned.as_bytes();
    let mut results = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(end) = match_rust_char_literal_end(cleaned, i) {
            i = end;
            continue;
        }
        if matches!(b, b'r' | b'b')
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let j_opt = if b == b'r' {
                Some(i + 1)
            } else if bytes.get(i + 1) == Some(&b'r') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(mut j) = j_opt {
                let mut hashes = 0usize;
                while bytes.get(j) == Some(&b'#') {
                    hashes += 1;
                    j += 1;
                }
                if bytes.get(j) == Some(&b'"') {
                    let end_delim = format!("\"{}", "#".repeat(hashes));
                    i = match cleaned[j + 1..].find(&end_delim) {
                        Some(rel_end) => j + 1 + rel_end + end_delim.len(),
                        None => bytes.len(),
                    };
                    continue;
                }
            }
        }
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                let ch = cleaned[i..].chars().next().unwrap_or('"');
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let esc = cleaned[i..].chars().next().unwrap_or(' ');
                    i += esc.len_utf8();
                } else if ch == '"' {
                    break;
                }
            }
            continue;
        }
        if cleaned[i..].starts_with(&needle)
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let start = i + needle.len();
            let mut depth = 1usize;
            let mut j = start;
            while j < bytes.len() && depth > 0 {
                let ch_b = bytes[j];
                if let Some(end) = match_rust_char_literal_end(cleaned, j) {
                    j = end;
                    continue;
                }
                if matches!(ch_b, b'r' | b'b')
                    && (j == 0 || (!bytes[j - 1].is_ascii_alphanumeric() && bytes[j - 1] != b'_'))
                {
                    let k_opt = if ch_b == b'r' {
                        Some(j + 1)
                    } else if bytes.get(j + 1) == Some(&b'r') {
                        Some(j + 2)
                    } else {
                        None
                    };
                    if let Some(mut k) = k_opt {
                        let mut hashes = 0usize;
                        while bytes.get(k) == Some(&b'#') {
                            hashes += 1;
                            k += 1;
                        }
                        if bytes.get(k) == Some(&b'"') {
                            let end_delim = format!("\"{}", "#".repeat(hashes));
                            j = match cleaned[k + 1..].find(&end_delim) {
                                Some(rel_end) => k + 1 + rel_end + end_delim.len(),
                                None => bytes.len(),
                            };
                            continue;
                        }
                    }
                }
                if ch_b == b'"' {
                    j += 1;
                    while j < bytes.len() {
                        let sc = cleaned[j..].chars().next().unwrap_or('"');
                        j += sc.len_utf8();
                        if sc == '\\' && j < bytes.len() {
                            let esc = cleaned[j..].chars().next().unwrap_or(' ');
                            j += esc.len_utf8();
                        } else if sc == '"' {
                            break;
                        }
                    }
                    continue;
                }
                if ch_b == b'(' {
                    depth += 1;
                } else if ch_b == b')' {
                    depth -= 1;
                }
                j += 1;
            }
            if depth == 0 {
                let line_offset = cleaned[..i].bytes().filter(|&x| x == b'\n').count();
                results.push((line_offset, &cleaned[start..j - 1]));
                i = j;
                continue;
            }
        }
        let ch = cleaned[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
    }
    results
}

fn extract_rust_string_literals(expr: &str) -> Vec<String> {
    let bytes = expr.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = match_rust_char_literal_end(expr, i) {
            i = end;
            continue;
        }
        if bytes[i] == b'r'
            && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while bytes.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                let end_delim = format!("\"{}", "#".repeat(hashes));
                if let Some(rel_end) = expr[j + 1..].find(&end_delim) {
                    out.push(expr[j + 1..j + 1 + rel_end].to_string());
                    i = j + 1 + rel_end + end_delim.len();
                    continue;
                }
                break;
            }
        }
        if bytes[i] == b'"' {
            let mut j = i + 1;
            let mut buf = String::new();
            while j < bytes.len() {
                let ch = expr[j..].chars().next().unwrap_or('"');
                j += ch.len_utf8();
                if ch == '\\' && j < bytes.len() {
                    let esc = expr[j..].chars().next().unwrap_or(' ');
                    buf.push(esc);
                    j += esc.len_utf8();
                } else if ch == '"' {
                    out.push(buf);
                    break;
                } else {
                    buf.push(ch);
                }
            }
            i = j;
            continue;
        }
        let ch = expr[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
    }
    out
}

fn split_top_level_args(expr: &str) -> Vec<String> {
    let bytes = expr.as_bytes();
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(end) = match_rust_char_literal_end(expr, i) {
            cur.push_str(&expr[i..end]);
            i = end;
            continue;
        }
        if b == b'r' && (i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'))
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while bytes.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                let end_delim = format!("\"{}", "#".repeat(hashes));
                let end = match expr[j + 1..].find(&end_delim) {
                    Some(rel_end) => j + 1 + rel_end + end_delim.len(),
                    None => bytes.len(),
                };
                cur.push_str(&expr[i..end]);
                i = end;
                continue;
            }
        }
        if b == b'"' {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let ch = expr[i..].chars().next().unwrap_or('"');
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let esc = expr[i..].chars().next().unwrap_or(' ');
                    i += esc.len_utf8();
                } else if ch == '"' {
                    break;
                }
            }
            cur.push_str(&expr[start..i]);
            continue;
        }
        if matches!(b, b'(' | b'[' | b'{') {
            depth += 1;
            cur.push(b as char);
            i += 1;
            continue;
        }
        if matches!(b, b')' | b']' | b'}') {
            depth = depth.saturating_sub(1);
            cur.push(b as char);
            i += 1;
            continue;
        }
        if b == b',' && depth == 0 {
            args.push(cur.trim().to_string());
            cur.clear();
            i += 1;
            continue;
        }
        let ch = expr[i..].chars().next().unwrap_or(' ');
        cur.push(ch);
        i += ch.len_utf8();
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        args.push(tail.to_string());
    }
    args
}

fn contains_positive_total_var_refs_snapshot(code: &str) -> bool {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    for prefix in ["expect(totalVarRefs).toBe(", "totalVarRefs==="] {
        let mut rest = compact.as_str();
        while let Some(pos) = rest.find(prefix) {
            let after = &rest[pos + prefix.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(val) = digits.parse::<u64>()
                && val >= 1
            {
                let tail = &after[digits.len()..];
                if prefix.ends_with('(') {
                    if tail.starts_with(')') {
                        return true;
                    }
                } else if !tail
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    return true;
                }
            }
            rest = &rest[pos + prefix.len()..];
        }
    }
    false
}

fn run_check_no_low_value_test_antipattern(
    skill_slug: &str,
    lines: &[AddedDiffLine],
) -> SkillComplianceCheck {
    let mut evidence = Vec::new();
    let mut rs_groups: BTreeMap<&str, Vec<&AddedDiffLine>> = BTreeMap::new();

    for line in lines {
        if !is_test_path(&line.path) || is_rule_fixture_path(&line.path) {
            continue;
        }
        if line.path.ends_with(".rs") {
            rs_groups.entry(line.path.as_str()).or_default().push(line);
            continue;
        }
        if line.path.ends_with(".ts")
            || line.path.ends_with(".tsx")
            || line.path.ends_with(".js")
            || line.path.ends_with(".jsx")
        {
            let (code, _) = split_code_and_comments(&line.content, false);
            if contains_positive_total_var_refs_snapshot(&code) {
                evidence.push(format!(
                    "{}:{}: brittle totalVarRefs exact-count snapshot",
                    line.path, line.line_number
                ));
            }
        }
    }

    let src_exts = [
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".kt", ".kts", ".swift", ".py", ".css",
    ];
    for (path, file_lines) in rs_groups {
        let mut hunk_start = 0usize;
        while hunk_start < file_lines.len() {
            let mut hunk_end = hunk_start + 1;
            while hunk_end < file_lines.len()
                && file_lines[hunk_end].line_number == file_lines[hunk_end - 1].line_number + 1
            {
                hunk_end += 1;
            }
            let hunk = &file_lines[hunk_start..hunk_end];
            let joined = hunk
                .iter()
                .map(|l| l.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let cleaned = strip_rust_comments_preserving_newlines(&joined);

            for (offset, inner) in find_rust_macro_calls(&cleaned, "include_str") {
                let lits = extract_rust_string_literals(inner);
                let combined = lits.concat();
                if lits
                    .iter()
                    .any(|lit| src_exts.iter().any(|ext| lit.ends_with(ext)))
                    && !is_fixture_path_literal(&combined)
                {
                    let line_no = hunk
                        .get(offset)
                        .map_or(hunk[0].line_number, |l| l.line_number);
                    evidence.push(format!(
                        "{path}:{line_no}: source-file include_str! in test belongs in a static linter"
                    ));
                }
            }
            for (offset, inner) in find_rust_macro_calls(&cleaned, "assert_eq") {
                let args = split_top_level_args(inner);
                if args.len() >= 2
                    && ((is_upper_snake_const_ident(&args[0])
                        && is_rust_string_literal_expr(&args[1]))
                        || (is_rust_string_literal_expr(&args[0])
                            && is_upper_snake_const_ident(&args[1])))
                {
                    let line_no = hunk
                        .get(offset)
                        .map_or(hunk[0].line_number, |l| l.line_number);
                    evidence.push(format!(
                        "{path}:{line_no}: constant literal self-mirror assert_eq!(CONST, \"...\")"
                    ));
                }
            }

            hunk_start = hunk_end;
        }
    }

    let status = if evidence.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN.to_string(),
        status,
        evidence,
    }
}

fn check_ids_for_skill(skill_id: &str) -> &'static [&'static str] {
    match skill_id {
        "coding-and-review-principles" => &[
            CHECK_NO_LINT_SUPPRESSION,
            CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN,
        ],
        "comment-authoring-discipline" => &[CHECK_NO_LINT_SUPPRESSION],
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
        "code-generation-discipline" | "tdd" => {
            &[CHECK_TEST_EVIDENCE, CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN]
        }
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
    let added_lines = parse_unified_diff_added_lines(diff_text);
    let mut executed_checks = BTreeSet::new();
    let mut compliance_checks = Vec::new();
    let mut advisory_only = Vec::new();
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
                    run_check_test_evidence(&skill.id, &added_lines, options.require_test_evidence)
                }
                CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN => {
                    run_check_no_low_value_test_antipattern(&skill.id, &added_lines)
                }
                _ => continue,
            };
            compliance_checks.push(result);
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
    let mut report = verify_diff_text(
        &workspace_root.display().to_string(),
        &resolution,
        &diff_text,
        options,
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
