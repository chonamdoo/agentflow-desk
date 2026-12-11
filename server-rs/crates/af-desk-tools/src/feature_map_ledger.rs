use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_protocol::capabilities::CapabilityId;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::completion_report::{CompletionReport, SCHEMA_VERSION as COMPLETION_REPORT_SCHEMA};
use crate::feature_map::{
    is_rust_test_file, parse_cited_tokens_str, strip_rust_cfg_test, verify_feature_map_with_options,
};

const UI_SELECTOR_KINDS: [&str; 4] = ["testid", "gpui-id", "ios-id", "android-tag"];
const TEMPLATE_JOURNEY_FILE: &str = "TEMPLATE.journey.json";
const VERIFIED_EVIDENCE_PATH_PREFIXES: [&str; 4] = [
    "server-rs/crates/",
    "app/apps/",
    "experiments/desk-gpui/crates/",
    "mobile/",
];

const COMPLETION_BINDING_VIOLATION_CODES: [&str; 2] =
    ["stale_completion_report", "invalid_completion_report"];

static SELF_TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerCheckMode {
    Warn,
    Block,
    Off,
}

impl LedgerCheckReport {
    pub fn has_completion_binding_violation(&self) -> bool {
        self.violations
            .iter()
            .any(|v| COMPLETION_BINDING_VIOLATION_CODES.contains(&v.code.as_str()))
    }
}

impl LedgerCheckMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warn" => Ok(Self::Warn),
            "block" => Ok(Self::Block),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "Invalid ledger mode '{other}' (expected warn, block, or off)"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerViolation {
    pub code: String,
    pub line: usize,
    pub feature: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerCheckReport {
    pub mode: LedgerCheckMode,
    pub ledger_table_found: bool,
    pub effect_rows_checked: usize,
    pub hidden_rows_checked: usize,
    pub hidden_annotations_checked: usize,
    pub completion_report_loaded: bool,
    pub violations: Vec<LedgerViolation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JourneyExecResult {
    Passed,
    NotRun,
    Failed(Option<i32>),
}

#[derive(Debug, Default)]
struct ParsedCompletionReport {
    commit_sha: String,
    tree_sha: String,
    journeys: BTreeMap<String, JourneyExecResult>,
    redlist: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
enum Section10TableKind {
    PromiseLedger {
        feature_col: usize,
        status_col: usize,
        effect_col: usize,
    },
    HiddenSurface {
        feature_col: usize,
        cap_col: usize,
        selector_col: Option<usize>,
        status_col: usize,
    },
    OtherStatus {
        feature_col: usize,
        status_col: usize,
    },
}

fn push_violation(
    violations: &mut Vec<LedgerViolation>,
    code: &str,
    line: usize,
    feature: impl Into<String>,
    detail: impl Into<String>,
) {
    violations.push(LedgerViolation {
        code: code.to_string(),
        line,
        feature: feature.into(),
        detail: detail.into(),
    });
}

fn split_markdown_table_row(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('|') || !trimmed.ends_with('|') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            current.push('|');
            let _ = chars.next();
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());
    Some(cells)
}

fn is_table_separator(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let t = cell.trim();
            !t.is_empty()
                && t.contains('-')
                && t.chars().all(|c| matches!(c, '-' | ':' | ' ' | '\t'))
        })
}

fn strip_backticks(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('`') && t.ends_with('`') {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn extract_status_tag(raw: &str) -> (String, String) {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix('`')
        && let Some(end) = rest.find('`')
    {
        let tag = rest[..end].trim().to_string();
        let qualifier = rest[end + 1..].trim().to_string();
        return (tag, qualifier);
    }
    (strip_backticks(t), String::new())
}

fn parse_line_spec_max(line_part: &str) -> Option<usize> {
    let mut max_line = 0usize;
    let mut saw_any = false;
    for segment in line_part.split(',') {
        let seg = segment.trim();
        if seg.is_empty() {
            return None;
        }
        if let Some((start_raw, end_raw)) = seg.split_once('-') {
            let start_str = start_raw
                .trim()
                .strip_prefix('L')
                .unwrap_or(start_raw.trim());
            let end_str = end_raw.trim().strip_prefix('L').unwrap_or(end_raw.trim());
            if start_str.is_empty()
                || end_str.is_empty()
                || !start_str.bytes().all(|b| b.is_ascii_digit())
                || !end_str.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let start: usize = start_str.parse().ok()?;
            let end: usize = end_str.parse().ok()?;
            if start == 0 || end < start {
                return None;
            }
            max_line = max_line.max(end);
            saw_any = true;
        } else {
            let num_str = seg.strip_prefix('L').unwrap_or(seg);
            if num_str.is_empty() || !num_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let num: usize = num_str.parse().ok()?;
            if num == 0 {
                return None;
            }
            max_line = max_line.max(num);
            saw_any = true;
        }
    }
    saw_any.then_some(max_line)
}

fn has_verified_repo_file_evidence(repo_root: &Path, line: &str) -> bool {
    for span in extract_backtick_spans(line) {
        let trimmed = span.trim();
        let Some((path_part, line_part)) = trimmed.split_once(':') else {
            continue;
        };
        if path_part.contains("..")
            || path_part.starts_with('/')
            || !VERIFIED_EVIDENCE_PATH_PREFIXES
                .iter()
                .any(|prefix| path_part.starts_with(prefix))
        {
            continue;
        }
        let Some(max_line) = parse_line_spec_max(line_part) else {
            continue;
        };
        let full_path = repo_root.join(path_part);
        if !full_path.is_file() {
            continue;
        }
        let Ok(contents) = fs::read_to_string(&full_path) else {
            continue;
        };
        let total_lines = contents.lines().count();
        if total_lines > 0 && max_line <= total_lines {
            return true;
        }
    }
    false
}

fn extract_backtick_spans(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'`' {
            let start = pos + 1;
            if let Some(rel) = text[start..].find('`') {
                let inner = text[start..start + rel].trim();
                if !inner.is_empty() {
                    out.push(inner.to_string());
                }
                pos = start + rel + 1;
                continue;
            }
        }
        pos += 1;
    }
    out
}

fn is_placeholder_effect(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    lower.is_empty() || matches!(lower.as_str(), "-" | "—" | "–" | "none" | "n/a" | "없음")
}

fn extract_effect_ids(cell: &str) -> Vec<String> {
    let spans = extract_backtick_spans(cell);
    let raw_items: Vec<String> = if !spans.is_empty() {
        spans
    } else {
        cell.split(',')
            .map(|part| part.trim().to_string())
            .collect()
    };
    let mut out = Vec::new();
    for item in raw_items {
        let trimmed = item.trim();
        if !is_placeholder_effect(trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn is_cap_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

pub fn extract_hidden_annotations(line: &str) -> Vec<Result<String, String>> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut in_backticks = false;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'`' {
            in_backticks = !in_backticks;
            pos += 1;
            continue;
        }
        if !in_backticks && bytes[pos..].starts_with(b"hidden:") {
            let boundary_ok = pos == 0
                || !(bytes[pos - 1].is_ascii_alphanumeric()
                    || bytes[pos - 1] == b'_'
                    || bytes[pos - 1] == b'-');
            if boundary_ok {
                let mut cur = pos + b"hidden:".len();
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if bytes.get(cur) == Some(&b'`') {
                    let start = cur + 1;
                    if let Some(rel) = line[start..].find('`') {
                        let val = line[start..start + rel].trim();
                        if val.is_empty() {
                            out.push(Err("empty hidden capability annotation".to_string()));
                        } else {
                            out.push(Ok(val.to_string()));
                        }
                        pos = start + rel + 1;
                        continue;
                    }
                    out.push(Err("unterminated backtick in hidden annotation".to_string()));
                    break;
                }
                let start = cur;
                while cur < bytes.len() && is_cap_id_byte(bytes[cur]) {
                    cur += 1;
                }
                if cur > start {
                    out.push(Ok(line[start..cur].to_string()));
                    pos = cur;
                    continue;
                }
                out.push(Err("missing capability ID after hidden:".to_string()));
                pos = cur;
                continue;
            }
        }
        pos += 1;
    }
    out
}

fn has_ui_selector(text: &str) -> bool {
    parse_cited_tokens_str(text)
        .iter()
        .any(|tok| UI_SELECTOR_KINDS.contains(&tok.kind.as_str()))
}

fn known_capability_variants() -> BTreeMap<&'static str, String> {
    CapabilityId::ALL
        .iter()
        .map(|cap| (cap.id(), format!("{cap:?}")))
        .collect()
}

fn walk_files(root: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(suffix))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn to_rel_posix(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn discover_journeys(repo_root: &Path, sub_dir: &str) -> BTreeMap<String, String> {
    let dir = repo_root.join(sub_dir);
    let mut out = BTreeMap::new();
    for path in walk_files(&dir, ".journey.json") {
        if path.file_name().and_then(|n| n.to_str()) == Some(TEMPLATE_JOURNEY_FILE) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(id) = val
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.insert(id.to_string(), to_rel_posix(&path, repo_root));
        }
    }
    out
}

fn parse_capability_rows_in_source(source: &str, states: &mut BTreeMap<String, String>) {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = source[pos..].find("capability:") {
        let mut cur = pos + rel + "capability:".len();
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        let prefix = if bytes[cur..].starts_with(b"Capability::") {
            "Capability::"
        } else if bytes[cur..].starts_with(b"CapabilityId::") {
            "CapabilityId::"
        } else {
            pos = cur;
            continue;
        };
        cur += prefix.len();
        let var_start = cur;
        while cur < bytes.len() && (bytes[cur].is_ascii_alphanumeric() || bytes[cur] == b'_') {
            cur += 1;
        }
        let variant = &source[var_start..cur];
        if variant.is_empty() {
            pos = cur;
            continue;
        }
        let block_end = source[cur..]
            .find('}')
            .map(|off| cur + off)
            .unwrap_or(bytes.len());
        let block = &source[cur..block_end];
        if let Some(st_rel) = block.find("state:") {
            let mut st_cur = cur + st_rel + "state:".len();
            while st_cur < block_end && bytes[st_cur].is_ascii_whitespace() {
                st_cur += 1;
            }
            let st_start = st_cur;
            while st_cur < block_end
                && (bytes[st_cur].is_ascii_alphanumeric() || bytes[st_cur] == b'_')
            {
                st_cur += 1;
            }
            let state_name = &source[st_start..st_cur];
            if !state_name.is_empty() {
                states.insert(variant.to_string(), state_name.to_string());
            }
        }
        pos = block_end;
    }
}

fn collect_server_capability_states(repo_root: &Path) -> Option<BTreeMap<String, String>> {
    let cap_dir = repo_root
        .join("server-rs")
        .join("crates")
        .join("af-desk-server")
        .join("src")
        .join("capability");
    if !cap_dir.is_dir() {
        return None;
    }
    let mut states = BTreeMap::new();
    for path in walk_files(&cap_dir, ".rs") {
        let rel = to_rel_posix(&path, &cap_dir);
        if is_rust_test_file(&rel) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let prod = strip_rust_cfg_test(&raw);
        parse_capability_rows_in_source(&prod, &mut states);
    }
    Some(states)
}

fn git_command(repo_root: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR");
    command
}

fn git_command_output(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    run_git_command(git_command(repo_root, args), args)
}

fn self_test_git_output(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = git_command(repo_root, args);
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT");
    run_git_command(command, args)
}

fn run_git_command(mut command: Command, args: &[&str]) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|err| format!("failed to run git {}: {err}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_rev_parse(repo_root: &Path, rev: &str) -> Result<String, String> {
    git_command_output(repo_root, &["rev-parse", rev]).map(|out| out.trim().to_string())
}

fn git_status_porcelain(repo_root: &Path) -> Result<String, String> {
    git_command_output(
        repo_root,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    )
}

fn load_completion_report(path: &Path) -> Result<ParsedCompletionReport, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read completion report {}: {err}", path.display()))?;
    let report: CompletionReport = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "Failed to parse completion report {}: {err}",
            path.display()
        )
    })?;
    if report.schema_version != COMPLETION_REPORT_SCHEMA {
        return Err(format!(
            "Unsupported completion report schemaVersion {} (expected {COMPLETION_REPORT_SCHEMA})",
            report.schema_version
        ));
    }
    let mut parsed = ParsedCompletionReport {
        commit_sha: report.commit_sha,
        tree_sha: report.tree_sha,
        ..ParsedCompletionReport::default()
    };
    for cmd in report.commands {
        if let Some(rel_path) = cmd.id.strip_prefix("journey:") {
            let result = if cmd.status != "executed" {
                JourneyExecResult::NotRun
            } else if cmd.exit_code == Some(0) {
                JourneyExecResult::Passed
            } else {
                JourneyExecResult::Failed(cmd.exit_code)
            };
            parsed.journeys.insert(rel_path.to_string(), result);
        }
    }
    for rec in report.redlist {
        parsed.redlist.insert(rec.path, rec.outcome);
    }
    Ok(parsed)
}

fn classify_section10_header(cells: &[String]) -> Option<Section10TableKind> {
    let mut status_col = None;
    let mut effect_col = None;
    let mut cap_col = None;
    let mut selector_col = None;

    for (idx, cell) in cells.iter().enumerate() {
        let trimmed = cell.trim();
        let lower = trimmed.to_ascii_lowercase();
        if trimmed == "상태" || lower == "status" {
            status_col = Some(idx);
        } else if lower == "effect" {
            effect_col = Some(idx);
        } else if trimmed.contains("능력 표지")
            || lower == "capability"
            || lower == "capability_id"
            || lower == "capability id"
        {
            cap_col = Some(idx);
        } else if trimmed.contains("선택자") || lower.contains("selector") {
            selector_col = Some(idx);
        }
    }

    let status_idx = status_col?;
    if let Some(effect_idx) = effect_col {
        return Some(Section10TableKind::PromiseLedger {
            feature_col: 0,
            status_col: status_idx,
            effect_col: effect_idx,
        });
    }
    if let Some(cap_idx) = cap_col {
        return Some(Section10TableKind::HiddenSurface {
            feature_col: 0,
            cap_col: cap_idx,
            selector_col,
            status_col: status_idx,
        });
    }
    Some(Section10TableKind::OtherStatus {
        feature_col: 0,
        status_col: status_idx,
    })
}

fn check_server_capability_disabled(
    cap_id: &str,
    variant: &str,
    server_states: Option<&BTreeMap<String, String>>,
    line: usize,
    feature: &str,
    violations: &mut Vec<LedgerViolation>,
) {
    let Some(states) = server_states else {
        push_violation(
            violations,
            "server_capability_registry_missing",
            line,
            feature,
            format!(
                "server capability registry directory is missing; cannot verify hidden capability '{cap_id}' (Capability::{variant})"
            ),
        );
        return;
    };
    match states.get(variant) {
        Some(st) if st == "disabled" => {}
        Some(other) => push_violation(
            violations,
            "hidden_capability_not_disabled",
            line,
            feature,
            format!(
                "hidden capability '{cap_id}' (Capability::{variant}) is '{other}' in server registry, expected 'disabled'"
            ),
        ),
        None => push_violation(
            violations,
            "hidden_capability_not_registered",
            line,
            feature,
            format!(
                "hidden capability '{cap_id}' (Capability::{variant}) is not registered in server capability table"
            ),
        ),
    }
}

pub fn verify_feature_map_ledger(
    repo_root: &Path,
    feature_map_text: &str,
    mode: LedgerCheckMode,
    completion_report_path: Option<&Path>,
) -> LedgerCheckReport {
    if mode == LedgerCheckMode::Off {
        return LedgerCheckReport {
            mode,
            ledger_table_found: false,
            effect_rows_checked: 0,
            hidden_rows_checked: 0,
            hidden_annotations_checked: 0,
            completion_report_loaded: false,
            violations: Vec::new(),
        };
    }

    let known_caps = known_capability_variants();
    let server_states = collect_server_capability_states(repo_root);
    let active_journeys = discover_journeys(repo_root, "tests/journeys");
    let redlist_journeys = discover_journeys(repo_root, "tests/journeys-redlist");

    let mut violations = Vec::new();
    let (completion_report, completion_report_loaded) = match completion_report_path {
        Some(path) => match load_completion_report(path) {
            Ok(parsed) => {
                match git_rev_parse(repo_root, "--show-toplevel") {
                    Ok(toplevel) => {
                        let same_root = matches!(
                            (fs::canonicalize(&toplevel), fs::canonicalize(repo_root)),
                            (Ok(top), Ok(root)) if top == root
                        );
                        if !same_root {
                            push_violation(
                                &mut violations,
                                "stale_completion_report",
                                1,
                                "completion-report",
                                format!(
                                    "repo root {} is not the git toplevel {toplevel}; completion report cannot be bound to this checkout",
                                    repo_root.display()
                                ),
                            );
                        }
                        match (
                            git_rev_parse(repo_root, "HEAD"),
                            git_rev_parse(repo_root, "HEAD^{tree}"),
                        ) {
                            (Ok(head_sha), Ok(head_tree_sha)) => {
                                if parsed.commit_sha != head_sha || parsed.tree_sha != head_tree_sha
                                {
                                    push_violation(
                                        &mut violations,
                                        "stale_completion_report",
                                        1,
                                        "completion-report",
                                        format!(
                                            "completion report commit/tree ({}/{}) does not match repo HEAD ({head_sha}/{head_tree_sha})",
                                            parsed.commit_sha, parsed.tree_sha
                                        ),
                                    );
                                }
                            }
                            (Err(err), _) | (_, Err(err)) => {
                                push_violation(
                                    &mut violations,
                                    "stale_completion_report",
                                    1,
                                    "completion-report",
                                    format!(
                                        "unable to verify completion report against git HEAD: {err}"
                                    ),
                                );
                            }
                        }
                        match git_status_porcelain(repo_root) {
                            Ok(status) => {
                                if !status.trim().is_empty() {
                                    let sample = status.lines().next().unwrap_or("").trim();
                                    push_violation(
                                        &mut violations,
                                        "stale_completion_report",
                                        1,
                                        "completion-report",
                                        format!(
                                            "working tree is dirty; completion report cannot be verified against uncommitted changes ({sample})"
                                        ),
                                    );
                                }
                            }
                            Err(err) => {
                                push_violation(
                                    &mut violations,
                                    "stale_completion_report",
                                    1,
                                    "completion-report",
                                    format!("unable to verify git working tree cleanliness: {err}"),
                                );
                            }
                        }
                    }
                    Err(err) => {
                        push_violation(
                            &mut violations,
                            "stale_completion_report",
                            1,
                            "completion-report",
                            format!(
                                "completion report requires a git repository (git rev-parse --show-toplevel failed): {err}"
                            ),
                        );
                    }
                }
                (Some(parsed), true)
            }
            Err(err) => {
                push_violation(
                    &mut violations,
                    "invalid_completion_report",
                    1,
                    "completion-report",
                    err,
                );
                (None, false)
            }
        },
        None => (None, false),
    };

    let lines: Vec<&str> = feature_map_text.lines().collect();
    let mut in_section_10 = false;
    let mut ledger_table_found = false;
    let mut ledger_header_line = 0usize;
    let mut usable_ledger_rows = 0usize;
    let mut redlist_ledger_rows = 0usize;
    let mut effect_rows_checked = 0usize;
    let mut hidden_rows_checked = 0usize;
    let mut hidden_annotations_checked = 0usize;
    let mut ledger_hidden_caps: BTreeSet<String> = BTreeSet::new();
    let mut outside_hidden_annotations: Vec<(usize, String, bool, Result<String, String>)> =
        Vec::new();

    let mut pending_header: Option<(usize, Vec<String>)> = None;
    let mut active_table: Option<Section10TableKind> = None;

    for (idx, raw_line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.starts_with("## ") {
            in_section_10 = trimmed.starts_with("## 10.") || trimmed.starts_with("## 10 ");
            pending_header = None;
            active_table = None;
            continue;
        }
        if trimmed.starts_with("### ") || trimmed.starts_with("---") {
            pending_header = None;
            active_table = None;
            continue;
        }

        if !in_section_10 {
            let annotations = extract_hidden_annotations(raw_line);
            if !annotations.is_empty() {
                let has_sel = has_ui_selector(raw_line);
                let label = split_markdown_table_row(raw_line)
                    .and_then(|cells| cells.first().cloned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("line:{line_no}"));
                for ann in annotations {
                    hidden_annotations_checked += 1;
                    outside_hidden_annotations.push((line_no, label.clone(), has_sel, ann));
                }
            }
            continue;
        }

        let Some(cells) = split_markdown_table_row(raw_line) else {
            pending_header = None;
            active_table = None;
            continue;
        };

        if let Some((hdr_line, hdr_cells)) = pending_header.take() {
            if is_table_separator(&cells) {
                let kind = classify_section10_header(&hdr_cells);
                if matches!(kind, Some(Section10TableKind::PromiseLedger { .. })) {
                    ledger_table_found = true;
                    if ledger_header_line == 0 {
                        ledger_header_line = hdr_line;
                    }
                }
                active_table = kind;
                continue;
            }
            active_table = None;
        }

        if active_table.is_none() {
            pending_header = Some((line_no, cells));
            continue;
        }

        match active_table.as_ref() {
            Some(Section10TableKind::PromiseLedger {
                feature_col,
                status_col,
                effect_col,
            }) => {
                effect_rows_checked += 1;
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let status_raw = cells.get(*status_col).map(|s| s.as_str()).unwrap_or("");
                let (status, _qualifier) = extract_status_tag(status_raw);
                let effect_cell = cells.get(*effect_col).map(|s| s.as_str()).unwrap_or("");
                let effects = extract_effect_ids(effect_cell);

                if status == "redlist" {
                    redlist_ledger_rows += 1;
                    if effects.is_empty() {
                        push_violation(
                            &mut violations,
                            "redlist_missing_effect",
                            line_no,
                            feature,
                            "redlist row must reference at least one journey in effect column",
                        );
                        continue;
                    }
                    let mut in_redlist = 0usize;
                    let mut in_active = 0usize;
                    for eid in &effects {
                        if let Some(rel_path) = redlist_journeys.get(eid) {
                            in_redlist += 1;
                            if let Some(rep) = &completion_report {
                                match rep.redlist.get(rel_path).map(String::as_str) {
                                    Some("still_red") => {}
                                    Some("unexpected_pass") => push_violation(
                                        &mut violations,
                                        "redlist_unexpected_pass",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) passed unexpectedly; move it to tests/journeys/regression/ and update status"
                                        ),
                                    ),
                                    Some("harness_error") => push_violation(
                                        &mut violations,
                                        "redlist_harness_error",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) hit harness_error in completion report"
                                        ),
                                    ),
                                    Some("not_run") => push_violation(
                                        &mut violations,
                                        "redlist_not_run",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) has outcome=not_run in completion report"
                                        ),
                                    ),
                                    Some(other) => push_violation(
                                        &mut violations,
                                        "redlist_unknown_outcome",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) has unexpected outcome '{other}' in completion report"
                                        ),
                                    ),
                                    None => push_violation(
                                        &mut violations,
                                        "redlist_not_in_report",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) is absent from completion report"
                                        ),
                                    ),
                                }
                            }
                        } else if active_journeys.contains_key(eid) {
                            in_active += 1;
                        } else {
                            push_violation(
                                &mut violations,
                                "missing_journey_file",
                                line_no,
                                feature,
                                format!(
                                    "redlist row references missing journey '{eid}' (not found in tests/journeys-redlist/ or tests/journeys/)"
                                ),
                            );
                        }
                    }
                    if in_redlist == 0 && in_active > 0 {
                        push_violation(
                            &mut violations,
                            "stale_redlist_status",
                            line_no,
                            feature,
                            "redlist row only references journeys already in tests/journeys/; update status from 'redlist'",
                        );
                    }
                } else if status == "hidden" {
                    hidden_rows_checked += 1;
                    let annotations = extract_hidden_annotations(raw_line);
                    let mut valid_caps = Vec::new();
                    for ann in annotations {
                        hidden_annotations_checked += 1;
                        match ann {
                            Ok(cap) => {
                                if let Some(variant) = known_caps.get(cap.as_str()) {
                                    valid_caps.push((cap.clone(), variant.clone()));
                                    ledger_hidden_caps.insert(cap);
                                } else {
                                    push_violation(
                                        &mut violations,
                                        "hidden_unknown_capability",
                                        line_no,
                                        feature,
                                        format!(
                                            "hidden ledger row references unknown capability '{cap}'"
                                        ),
                                    );
                                }
                            }
                            Err(msg) => push_violation(
                                &mut violations,
                                "hidden_malformed_annotation",
                                line_no,
                                feature,
                                msg,
                            ),
                        }
                    }
                    if valid_caps.is_empty() {
                        for tok in extract_backtick_spans(effect_cell) {
                            if let Some(variant) = known_caps.get(tok.as_str()) {
                                valid_caps.push((tok.clone(), variant.clone()));
                                ledger_hidden_caps.insert(tok);
                            }
                        }
                    }
                    if valid_caps.is_empty() {
                        push_violation(
                            &mut violations,
                            "hidden_missing_capability",
                            line_no,
                            feature,
                            "hidden ledger row must reference a valid CapabilityId (e.g. hidden: `cap.id`)",
                        );
                    } else {
                        for (cap, variant) in &valid_caps {
                            check_server_capability_disabled(
                                cap,
                                variant,
                                server_states.as_ref(),
                                line_no,
                                feature,
                                &mut violations,
                            );
                        }
                    }
                } else {
                    usable_ledger_rows += 1;
                    if effects.is_empty() {
                        push_violation(
                            &mut violations,
                            "missing_effect_journey",
                            line_no,
                            feature,
                            format!(
                                "usable ledger row (status='{status}') has no effect journey; must list >=1 passing effect journey or be marked 'redlist'/'hidden'"
                            ),
                        );
                        continue;
                    }
                    for eid in &effects {
                        if let Some(rel_path) = active_journeys.get(eid) {
                            if let Some(rep) = &completion_report {
                                match rep.journeys.get(rel_path) {
                                    Some(JourneyExecResult::Passed) => {}
                                    Some(JourneyExecResult::NotRun) => push_violation(
                                        &mut violations,
                                        "journey_not_run",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) has status=not_run in completion report"
                                        ),
                                    ),
                                    Some(JourneyExecResult::Failed(code)) => push_violation(
                                        &mut violations,
                                        "journey_failed",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) failed in completion report (exit_code={code:?})"
                                        ),
                                    ),
                                    None => push_violation(
                                        &mut violations,
                                        "journey_not_in_report",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) is absent from completion report"
                                        ),
                                    ),
                                }
                            }
                        } else if let Some(red_path) = redlist_journeys.get(eid) {
                            push_violation(
                                &mut violations,
                                "usable_row_points_to_redlist",
                                line_no,
                                feature,
                                format!(
                                    "usable ledger row (status='{status}') references redlist journey '{eid}' ({red_path}); mark row 'redlist' or move passing journey to tests/journeys/"
                                ),
                            );
                        } else {
                            push_violation(
                                &mut violations,
                                "missing_journey_file",
                                line_no,
                                feature,
                                format!(
                                    "usable ledger row (status='{status}') references missing effect journey '{eid}' (no matching .journey.json in tests/journeys/)"
                                ),
                            );
                        }
                    }
                }
            }
            Some(Section10TableKind::HiddenSurface {
                feature_col,
                cap_col,
                selector_col,
                status_col,
            }) => {
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let (status, qualifier) =
                    extract_status_tag(cells.get(*status_col).map(|s| s.as_str()).unwrap_or(""));
                if status != "hidden" || !qualifier.is_empty() {
                    push_violation(
                        &mut violations,
                        "hidden_invalid_status",
                        line_no,
                        feature,
                        format!(
                            "hidden surface table row must have exact status 'hidden' (got '{status}' qualifier='{qualifier}')"
                        ),
                    );
                    continue;
                }
                hidden_rows_checked += 1;
                let cap_cell = cells.get(*cap_col).map(|s| s.as_str()).unwrap_or("");
                let cap_id = extract_backtick_spans(cap_cell)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| strip_backticks(cap_cell));

                if cap_id.is_empty() {
                    push_violation(
                        &mut violations,
                        "hidden_missing_capability",
                        line_no,
                        feature,
                        "hidden surface row has empty capability ID column",
                    );
                } else if let Some(variant) = known_caps.get(cap_id.as_str()) {
                    ledger_hidden_caps.insert(cap_id.clone());
                    check_server_capability_disabled(
                        &cap_id,
                        variant,
                        server_states.as_ref(),
                        line_no,
                        feature,
                        &mut violations,
                    );
                } else {
                    push_violation(
                        &mut violations,
                        "hidden_unknown_capability",
                        line_no,
                        feature,
                        format!("hidden surface row references unknown CapabilityId '{cap_id}'"),
                    );
                }

                if let Some(sel_idx) = selector_col {
                    let sel_cell = cells.get(*sel_idx).map(|s| s.as_str()).unwrap_or("");
                    if !has_ui_selector(sel_cell) {
                        push_violation(
                            &mut violations,
                            "hidden_missing_selector",
                            line_no,
                            feature,
                            "hidden surface row must cite at least one UI selector token",
                        );
                    }
                    let annotations = extract_hidden_annotations(sel_cell);
                    if annotations.is_empty() {
                        push_violation(
                            &mut violations,
                            "hidden_missing_annotation",
                            line_no,
                            feature,
                            "hidden surface row selector cell must include 'hidden: `<capability_id>`'",
                        );
                    } else {
                        for ann in annotations {
                            hidden_annotations_checked += 1;
                            match ann {
                                Ok(annot_cap) => {
                                    if !cap_id.is_empty() && annot_cap != cap_id {
                                        push_violation(
                                            &mut violations,
                                            "hidden_capability_mismatch",
                                            line_no,
                                            feature,
                                            format!(
                                                "hidden annotation '{annot_cap}' does not match capability column '{cap_id}'"
                                            ),
                                        );
                                    } else if !known_caps.contains_key(annot_cap.as_str()) {
                                        push_violation(
                                            &mut violations,
                                            "hidden_unknown_capability",
                                            line_no,
                                            feature,
                                            format!(
                                                "hidden annotation references unknown CapabilityId '{annot_cap}'"
                                            ),
                                        );
                                    }
                                }
                                Err(msg) => push_violation(
                                    &mut violations,
                                    "hidden_malformed_annotation",
                                    line_no,
                                    feature,
                                    msg,
                                ),
                            }
                        }
                    }
                }
            }
            Some(Section10TableKind::OtherStatus {
                feature_col,
                status_col,
            }) => {
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let (status, qualifier) =
                    extract_status_tag(cells.get(*status_col).map(|s| s.as_str()).unwrap_or(""));
                if status == "해당 없음" || status.eq_ignore_ascii_case("n/a") {
                    continue;
                }
                if status != "hidden" {
                    push_violation(
                        &mut violations,
                        "hidden_invalid_status",
                        line_no,
                        feature,
                        format!(
                            "§10 status table row must have status 'hidden' or '해당 없음' (got '{status}')"
                        ),
                    );
                    continue;
                }
                hidden_rows_checked += 1;
                let annotations = extract_hidden_annotations(raw_line);
                if annotations.is_empty() {
                    if !qualifier.is_empty() && has_verified_repo_file_evidence(repo_root, raw_line)
                    {
                        continue;
                    }
                    push_violation(
                        &mut violations,
                        "hidden_missing_capability",
                        line_no,
                        feature,
                        "hidden row in §10 must specify 'hidden: `<capability_id>`' or a verified server-enforcement alternative",
                    );
                } else {
                    for ann in annotations {
                        hidden_annotations_checked += 1;
                        match ann {
                            Ok(cap) => {
                                if let Some(variant) = known_caps.get(cap.as_str()) {
                                    ledger_hidden_caps.insert(cap.clone());
                                    check_server_capability_disabled(
                                        &cap,
                                        variant,
                                        server_states.as_ref(),
                                        line_no,
                                        feature,
                                        &mut violations,
                                    );
                                } else {
                                    push_violation(
                                        &mut violations,
                                        "hidden_unknown_capability",
                                        line_no,
                                        feature,
                                        format!(
                                            "hidden row references unknown CapabilityId '{cap}'"
                                        ),
                                    );
                                }
                            }
                            Err(msg) => push_violation(
                                &mut violations,
                                "hidden_malformed_annotation",
                                line_no,
                                feature,
                                msg,
                            ),
                        }
                    }
                }
            }
            None => {}
        }
    }

    for (line_no, label, has_sel, ann) in outside_hidden_annotations {
        match ann {
            Ok(cap) => {
                if let Some(variant) = known_caps.get(cap.as_str()) {
                    if (ledger_table_found || hidden_rows_checked > 0)
                        && !ledger_hidden_caps.contains(&cap)
                    {
                        push_violation(
                            &mut violations,
                            "hidden_not_in_ledger",
                            line_no,
                            &label,
                            format!(
                                "inline hidden annotation '{cap}' has no matching hidden row in §10"
                            ),
                        );
                    }
                    check_server_capability_disabled(
                        &cap,
                        variant,
                        server_states.as_ref(),
                        line_no,
                        &label,
                        &mut violations,
                    );
                } else {
                    push_violation(
                        &mut violations,
                        "hidden_unknown_capability",
                        line_no,
                        &label,
                        format!("inline hidden annotation references unknown CapabilityId '{cap}'"),
                    );
                }
                if !has_sel {
                    push_violation(
                        &mut violations,
                        "hidden_missing_selector",
                        line_no,
                        &label,
                        "inline hidden annotation line must cite at least one UI selector token",
                    );
                }
            }
            Err(msg) => push_violation(
                &mut violations,
                "hidden_malformed_annotation",
                line_no,
                &label,
                msg,
            ),
        }
    }

    if !ledger_table_found {
        push_violation(
            &mut violations,
            "missing_ledger_table",
            1,
            "§10",
            "Promise ledger table (§10 with status and effect columns) not found",
        );
    }

    if ledger_table_found
        && (usable_ledger_rows > 0 || redlist_ledger_rows > 0)
        && completion_report_path.is_none()
    {
        push_violation(
            &mut violations,
            "missing_completion_report",
            ledger_header_line.max(1),
            "§10",
            "no --completion-report JSON provided; last tool execution results for usable/redlist effect journeys are unverified (warn mode: warning, block mode: fail)",
        );
    }

    LedgerCheckReport {
        mode,
        ledger_table_found,
        effect_rows_checked,
        hidden_rows_checked,
        hidden_annotations_checked,
        completion_report_loaded,
        violations,
    }
}

fn generate_unpredictable_token(attempt: u64) -> String {
    let mut hasher = Sha256::new();
    #[cfg(unix)]
    {
        let mut os_bytes = [0u8; 16];
        if let Ok(mut urandom) = fs::File::open("/dev/urandom")
            && urandom.read_exact(&mut os_bytes).is_ok()
        {
            hasher.update(os_bytes);
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SELF_TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let rand_a = RandomState::new().build_hasher().finish();
    let rand_b = RandomState::new().build_hasher().finish();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(attempt.to_le_bytes());
    hasher.update(rand_a.to_le_bytes());
    hasher.update(rand_b.to_le_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

struct SelfTestTempDir {
    path: PathBuf,
}

impl SelfTestTempDir {
    fn new() -> Result<Self, String> {
        let base = env::temp_dir();
        for attempt in 0..64u64 {
            let token = generate_unpredictable_token(attempt);
            let path = base.join(format!("af-ledger-selftest-{token}"));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(format!("failed to create ledger self-test temp dir: {err}"));
                }
            }
        }
        Err("failed to allocate unique ledger self-test temp dir".to_string())
    }

    fn write(&self, rel: &str, body: &str) -> Result<PathBuf, String> {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to mkdir {}: {err}", parent.display()))?;
        }
        fs::write(&full, body)
            .map_err(|err| format!("failed to write {}: {err}", full.display()))?;
        Ok(full)
    }
}

impl Drop for SelfTestTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn build_probe_completion_report_json(commit_sha: &str, tree_sha: &str) -> String {
    serde_json::json!({
        "schemaVersion": COMPLETION_REPORT_SCHEMA,
        "commitSha": commit_sha,
        "treeSha": tree_sha,
        "baseRef": "origin/main",
        "baseSha": commit_sha,
        "environment": {
            "os": env::consts::OS,
            "arch": env::consts::ARCH,
            "rustcVersion": "rustc 1.94.1",
            "runnerBin": "af-journey-runner",
            "serverBin": "af-desk-server",
            "runnerBinSha256": null,
            "serverBinSha256": null
        },
        "runnerBinOverride": null,
        "serverBinOverride": null,
        "ciUnrunTestsPendingLines": 0,
        "policyModelOutputSha256": "0000000000000000000000000000000000000000000000000000000000000000",
        "redlistCount": 0,
        "normalizationRules": [],
        "commands": [
            {
                "id": "journey:tests/journeys/regression/x01-probe.journey.json",
                "command": "af-journey-runner run",
                "status": "executed",
                "exitCode": 0,
                "logSha256": "abc"
            }
        ],
        "redlist": [],
        "summary": {
            "commandsTotal": 1,
            "commandsPassed": 1,
            "commandsFailed": 0,
            "commandsNotRun": 0,
            "journeysTotal": 1,
            "journeysPassed": 1,
            "journeysFailed": 0,
            "journeysNotRun": 0,
            "redlistCount": 0,
            "redlistStillRed": 0,
            "redlistUnexpectedPass": 0,
            "redlistHarnessError": 0,
            "redlistNotRun": 0
        }
    })
    .to_string()
}

fn seed_self_test_probe_repo(tmp: &SelfTestTempDir) -> Result<(), String> {
    tmp.write("app/apps/web/src/App.tsx", r#"<div data-testid="probe" />"#)?;
    tmp.write(
        "experiments/desk-gpui/crates/desk-gpui/src/view.rs",
        "fn v() { div().id(\"probe-gpui\"); }\n",
    )?;
    tmp.write(
        "mobile/ios/App.swift",
        r#"v.accessibilityIdentifier("probe-ios")"#,
    )?;
    tmp.write(
        "mobile/android/App.kt",
        r#"Modifier.testTag("probe-android")"#,
    )?;
    tmp.write(
        "server-rs/crates/af-desk-server/src/routes_wave0.rs",
        r#"fn r(path: &str) -> bool { path == "/api/health" }"#,
    )?;
    tmp.write(
        "server-rs/crates/af-desk-server/src/capability/misc.rs",
        "pub const ROWS: &[Row] = &[Row { capability: Capability::AfParallelReview, routes: &[], state: disabled, }];\n",
    )?;
    tmp.write(
        "tests/journeys/regression/x01-probe.journey.json",
        r#"{"id":"X01-probe","steps":[]}"#,
    )?;
    Ok(())
}

pub fn run_ledger_self_test_probes() -> Result<usize, String> {
    let tmp = SelfTestTempDir::new()?;
    seed_self_test_probe_repo(&tmp)?;

    let header = concat!(
        "# Feature Map\n\n",
        "| Surface | Selectors |\n|---|---|\n",
        "| Web | `testid:probe` |\n",
        "| GPUI | `gpui-id:probe-gpui` |\n",
        "| iOS | `ios-id:probe-ios` |\n",
        "| Android | `android-tag:probe-android` |\n",
        "| API | `api:/api/health` |\n\n",
    );

    let probes: [(&str, String, &str); 6] = [
        (
            "missing_effect_journey",
            format!(
                "{header}## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P1 | 단언 | `api:/api/health` | `pass` | `-` |\n"
            ),
            "missing_effect_journey",
        ),
        (
            "missing_journey_file",
            format!(
                "{header}## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P2 | 단언 | `api:/api/health` | `pass` | `X999-nonexistent-probe` |\n"
            ),
            "missing_journey_file",
        ),
        (
            "missing_completion_report",
            format!(
                "{header}## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P3 | 단언 | `api:/api/health` | `pass` | `X01-probe` |\n"
            ),
            "missing_completion_report",
        ),
        (
            "stale_redlist_status",
            format!(
                "{header}## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P4 | 단언 | `api:/api/health` | `redlist` | `X01-probe` |\n"
            ),
            "stale_redlist_status",
        ),
        (
            "hidden_unknown_capability",
            format!(
                "{header}## 10. 정책·안전 약속 원장\n\n### 10.1 숨김\n\n| 기능 | 능력 표지 ID | 숨긴 선택자 | 근거 | 상태 |\n|---|---|---|---|---|\n| P5 | `nonexistent.cap_probe` | `testid:probe` (hidden: `nonexistent.cap_probe`) | ADR | `hidden` |\n"
            ),
            "hidden_unknown_capability",
        ),
        (
            "hidden_not_in_ledger",
            format!(
                "{header}## 1. 일반\n\n| Web | `testid:probe` (hidden: `af.parallel_review`) |\n\n## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P6 | 단언 | `api:/api/health` | `pass` | `X01-probe` |\n"
            ),
            "hidden_not_in_ledger",
        ),
    ];

    for (name, sample_md, expected_code) in &probes {
        let map_path = tmp.write(&format!("probe-{name}.md"), sample_md)?;
        let report =
            verify_feature_map_with_options(&tmp.path, &map_path, LedgerCheckMode::Block, None);
        if report.ok {
            return Err(format!(
                "ledger self-test probe '{name}' unexpectedly returned ok=true through verify_feature_map_with_options"
            ));
        }
        if !report.missing.is_empty() || report.error.is_some() {
            return Err(format!(
                "ledger self-test probe '{name}' failed selector check instead of ledger check: {report:?}"
            ));
        }
        let matched = report
            .ledger
            .as_ref()
            .is_some_and(|l| l.violations.iter().any(|v| v.code == *expected_code));
        if !matched {
            return Err(format!(
                "ledger self-test probe '{name}' did not trigger '{expected_code}' (got: {:?})",
                report.ledger
            ));
        }
    }

    let report_dir = SelfTestTempDir::new()?;
    let valid_map_body = format!(
        "{header}## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P7 | 단언 | `api:/api/health` | `pass` | `X01-probe` |\n"
    );
    let non_git_map = tmp.write("probe-non-git.md", &valid_map_body)?;
    let dummy_report = report_dir.write(
        "non-git-report.json",
        &build_probe_completion_report_json(
            "0000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000",
        ),
    )?;
    let non_git_report = verify_feature_map_with_options(
        &tmp.path,
        &non_git_map,
        LedgerCheckMode::Block,
        Some(&dummy_report),
    );
    let non_git_blocked = !non_git_report.ok
        && non_git_report.ledger.as_ref().is_some_and(|l| {
            l.violations
                .iter()
                .any(|v| v.code == "stale_completion_report")
        });
    if !non_git_blocked {
        return Err(format!(
            "ledger self-test probe 'missing_git_for_completion_report' did not trigger 'stale_completion_report' (got: {:?})",
            non_git_report.ledger
        ));
    }

    let git_tmp = SelfTestTempDir::new()?;
    seed_self_test_probe_repo(&git_tmp)?;
    let git_map = git_tmp.write("docs/qa/desk-feature-map.md", &valid_map_body)?;
    self_test_git_output(&git_tmp.path, &["init", "-q"])?;
    self_test_git_output(
        &git_tmp.path,
        &["config", "user.email", "probe@example.com"],
    )?;
    self_test_git_output(&git_tmp.path, &["config", "user.name", "Probe"])?;
    self_test_git_output(&git_tmp.path, &["add", "."])?;
    self_test_git_output(
        &git_tmp.path,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--no-verify",
            "-q",
            "-m",
            "probe init",
        ],
    )?;
    let head_sha = git_rev_parse(&git_tmp.path, "HEAD")?;
    let tree_sha = git_rev_parse(&git_tmp.path, "HEAD^{tree}")?;
    let bound_report = report_dir.write(
        "bound-report.json",
        &build_probe_completion_report_json(&head_sha, &tree_sha),
    )?;
    let clean_git_check = verify_feature_map_with_options(
        &git_tmp.path,
        &git_map,
        LedgerCheckMode::Block,
        Some(&bound_report),
    );
    if !clean_git_check.ok {
        return Err(format!(
            "ledger self-test clean git baseline unexpectedly failed: {:?}",
            clean_git_check
        ));
    }
    git_tmp.write("uncommitted-drift.txt", "dirty\n")?;
    let dirty_git_check = verify_feature_map_with_options(
        &git_tmp.path,
        &git_map,
        LedgerCheckMode::Block,
        Some(&bound_report),
    );
    let dirty_blocked = !dirty_git_check.ok
        && dirty_git_check.ledger.as_ref().is_some_and(|l| {
            l.violations
                .iter()
                .any(|v| v.code == "stale_completion_report")
        });
    if !dirty_blocked {
        return Err(format!(
            "ledger self-test probe 'dirty_tree_for_completion_report' did not trigger 'stale_completion_report' (got: {:?})",
            dirty_git_check.ledger
        ));
    }

    Ok(probes.len() + 2)
}

#[cfg(test)]
mod tests {
    use super::SelfTestTempDir;
    use std::fs;

    #[test]
    fn self_test_temp_dir_is_unpredictable_unique_and_private() {
        let first = SelfTestTempDir::new().expect("first temp dir");
        let second = SelfTestTempDir::new().expect("second temp dir");
        assert_ne!(first.path, second.path);
        assert!(first.path.is_dir());
        assert!(second.path.is_dir());

        let name = first
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf8 dir name");
        let predictable_prefix = format!("af-ledger-selftest-{}-", std::process::id());
        if let Some(rest) = name.strip_prefix(&predictable_prefix) {
            assert!(
                !rest.bytes().all(|b| b.is_ascii_digit()),
                "self-test temp dir name must not be predictable pid+counter: {name}"
            );
        }
        assert!(
            name.len() >= "af-ledger-selftest-".len() + 16,
            "self-test temp dir name must carry sufficient random suffix: {name}"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&first.path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700, "temp dir mode must be 0o700, got {mode:o}");
        }

        let first_path = first.path.clone();
        drop(first);
        assert!(!first_path.exists());
    }
}
