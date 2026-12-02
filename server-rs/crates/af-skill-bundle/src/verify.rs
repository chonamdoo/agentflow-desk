use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::SkillBundleError;
use crate::auto_resolve::{
    AutoSkillResolution, AutoSkillTaskKind, DEFAULT_MAX_AUTO_SKILLS, ResolvedAutoSkill,
    WorkspaceStack, resolve_auto_skills,
};
use crate::fs_no_follow::read_regular_file_no_follow;
use crate::registry::reviewed_releases;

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
/// Check ID verifying that host/MCP loaded-skill receipts were recorded and match immutable bundle digests.
pub const CHECK_LOADED_RECEIPT: &str = "loaded_receipt_present";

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
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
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
            for (needle, label) in [
                ("@file:Suppress", "@file:Suppress"),
                ("@SuppressWarnings", "@SuppressWarnings"),
                ("@Suppress", "@Suppress"),
            ] {
                if code.contains(needle) {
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
        let Some(check_id) = check_id_for_skill(&skill.id) else {
            advisory_only.push(skill.id.clone());
            continue;
        };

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
    } else if has_missing_tests || verified_receipts.is_empty() || !has_passed_check {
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

fn collect_untracked_workspace_diffs(workspace_root: &Path) -> String {
    let Ok(out) = Command::new("git")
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
    else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }

    let mut rel_paths: Vec<String> = out
        .stdout
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .filter_map(|slice| std::str::from_utf8(slice).ok())
        .map(ToString::to_string)
        .collect();
    rel_paths.sort();

    let mut synthetic = String::new();
    for rel in rel_paths.into_iter().take(MAX_UNTRACKED_FILES) {
        if !is_source_code_path(&rel) {
            continue;
        }
        let Ok(bytes) = read_regular_file_no_follow(workspace_root, &rel, MAX_UNTRACKED_FILE_BYTES)
        else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let line_count = text.lines().count();
        if line_count == 0 {
            continue;
        }
        synthetic.push_str(&format!("+++ b/{rel}\n@@ -0,0 +1,{line_count} @@\n"));
        for line in text.lines() {
            synthetic.push('+');
            synthetic.push_str(line);
            synthetic.push('\n');
        }
    }
    synthetic
}

fn collect_workspace_git_diff(
    workspace_root: &Path,
    base_ref: Option<&str>,
) -> Result<String, SkillBundleError> {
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
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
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
    if !untracked.is_empty() {
        if !tracked_diff.is_empty() && !tracked_diff.ends_with('\n') {
            tracked_diff.push('\n');
        }
        tracked_diff.push_str(&untracked);
    }
    Ok(tracked_diff)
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
    let diff_text = collect_workspace_git_diff(workspace_root, base_ref)?;
    Ok(verify_diff_text(
        &workspace_root.display().to_string(),
        &resolution,
        &diff_text,
        options,
    ))
}
