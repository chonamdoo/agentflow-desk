mod diff;
mod jsre;
mod jstext;
mod lockfile;
mod manifest;
mod patterns;

#[cfg(test)]
mod tests;

use self::diff::{normalize_repo_path, parse_unified_diff};
use self::jstext::{basename_of, cmp_utf16, has_control_char, trim, utf16_len};
use self::lockfile::{
    ManifestIndex, expected_lockfile_label, has_matching_changed_manifest,
    has_matching_updated_lockfile, inspect_lockfile_file, is_tracked_lockfile,
};
use self::manifest::{
    detect_manifest_gate_weakening, detect_package_json_gate_edit, detect_removed_package_scripts,
    inspect_manifest_file, is_package_json_non_dep_only_diff, is_tracked_manifest,
};
use self::patterns::{
    ASSERTION_PATTERNS, DEAD_TEST_BRANCH_PATTERNS, RUST_ASSERTION_PATTERNS, RUST_CRATE_CFG_GATE_RE,
    RUST_CRATE_SUPPRESSION_PATTERNS, RUST_MOD_TESTS_RE, RUST_NON_TEST_CFG_RE, RUST_SKIP_PATTERNS,
    RUST_TARGET_OS_NONE_RE, RUST_TEST_ATTR_RE, RUST_TEST_DECL_PATTERNS, SKIP_TEST_PATTERNS,
    SUPPRESSION_PRAGMA_PATTERNS, TAUTOLOGY_ASSERTION_PATTERNS, TEST_DECL_PATTERNS, any_match,
    is_excluded_non_collection_path, is_executable_test_file, is_gate_config_path,
    is_in_source_directory, is_in_test_directory, is_protected_symlink_target,
    is_protected_worker_path, is_snapshot_path, is_test_file_path, is_test_or_gate_path,
    strip_code_comments_and_strings,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;

pub const TEST_TAMPER_RULE_VERSION: &str = "2026.12.p1";

const DEFAULT_MAX_DIFF_BYTES: u64 = 16 * 1024 * 1024;
const MIN_MAX_DIFF_BYTES: u64 = 1024;
const MAX_ALLOWED_DIFF_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const SNIPPET_LIMIT: usize = 140;
const OVERRIDE_MESSAGE: &str =
    "Owner override proof must include valid approvalId, ownerId, decidedAt, and reason";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RuleId {
    DeletedTestFile,
    SkippedOrDisabledTest,
    LintOrTypeSuppression,
    GateOrConfigWeakening,
    ProtectedProfileOrHookEdit,
    MissingLockfileUpdate,
    UnpinnedDependencyRange,
    DiffSizeLimitExceeded,
    InvalidDiffPath,
    InvalidDiffFormat,
    InvalidOwnerOverride,
}

impl RuleId {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleId::DeletedTestFile => "deleted_test_file",
            RuleId::SkippedOrDisabledTest => "skipped_or_disabled_test",
            RuleId::LintOrTypeSuppression => "lint_or_type_suppression",
            RuleId::GateOrConfigWeakening => "gate_or_config_weakening",
            RuleId::ProtectedProfileOrHookEdit => "protected_profile_or_hook_edit",
            RuleId::MissingLockfileUpdate => "missing_lockfile_update",
            RuleId::UnpinnedDependencyRange => "unpinned_dependency_range",
            RuleId::DiffSizeLimitExceeded => "diff_size_limit_exceeded",
            RuleId::InvalidDiffPath => "invalid_diff_path",
            RuleId::InvalidDiffFormat => "invalid_diff_format",
            RuleId::InvalidOwnerOverride => "invalid_owner_override",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Snippet(Vec<u16>);

impl Snippet {
    pub fn from_line(line: &str) -> Snippet {
        let trimmed = trim(line);
        let mut units: Vec<u16> = trimmed.encode_utf16().take(SNIPPET_LIMIT + 1).collect();
        if units.len() > SNIPPET_LIMIT {
            units.truncate(SNIPPET_LIMIT);
            units.extend("...".encode_utf16());
        }
        Snippet(units)
    }

    pub fn utf16_units(&self) -> &[u16] {
        &self.0
    }

    pub fn to_string_lossy(&self) -> String {
        String::from_utf16_lossy(&self.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct JsNumber(f64);

impl JsNumber {
    pub(crate) fn new(value: f64) -> JsNumber {
        JsNumber(value)
    }

    pub fn value(self) -> f64 {
        self.0
    }

    pub fn to_js_string(self) -> String {
        let value = self.0;
        if !value.is_finite() {
            return "null".to_string();
        }
        if value == 0.0 {
            return "0".to_string();
        }
        if value.abs() >= 1e21 {
            return format!("{value:e}").replacen('e', "e+", 1);
        }
        format!("{value}")
    }
}

impl PartialEq for JsNumber {
    fn eq(&self, other: &JsNumber) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for JsNumber {}

impl PartialOrd for JsNumber {
    fn partial_cmp(&self, other: &JsNumber) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for JsNumber {
    fn cmp(&self, other: &JsNumber) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl std::fmt::Display for JsNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_js_string())
    }
}

impl From<i32> for JsNumber {
    fn from(value: i32) -> JsNumber {
        JsNumber(f64::from(value))
    }
}

impl From<u64> for JsNumber {
    fn from(value: u64) -> JsNumber {
        JsNumber(value as f64)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Violation {
    pub rule_id: RuleId,
    pub file: String,
    pub line: JsNumber,
    pub message: String,
    pub snippet: Option<Snippet>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChangedFileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ChangedFile {
    pub path: String,
    pub status: ChangedFileStatus,
    pub previous_path: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OwnerOverrideProof {
    pub approval_id: String,
    pub owner_id: String,
    pub decided_at: i64,
    pub reason: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OwnerOverrideContext {
    pub base_commit: Option<String>,
    pub head_commit: Option<String>,
    pub diff_sha256: String,
}

pub trait OwnerOverrideVerifier {
    fn verify(&self, proof: &OwnerOverrideProof, context: &OwnerOverrideContext) -> bool;
}

impl<F> OwnerOverrideVerifier for F
where
    F: Fn(&OwnerOverrideProof, &OwnerOverrideContext) -> bool,
{
    fn verify(&self, proof: &OwnerOverrideProof, context: &OwnerOverrideContext) -> bool {
        self(proof, context)
    }
}

pub struct OwnerOverrideRequest<'a> {
    pub proof: OwnerOverrideProof,
    pub verifier: &'a dyn OwnerOverrideVerifier,
}

pub struct TamperInput<'a> {
    pub unified_diff: &'a str,
    pub changed_files: &'a [ChangedFile],
    pub owner_override: Option<OwnerOverrideRequest<'a>>,
    pub base_commit: Option<&'a str>,
    pub head_commit: Option<&'a str>,
    pub enforce_lockfile_sync: bool,
    pub max_diff_bytes: Option<u64>,
}

impl<'a> TamperInput<'a> {
    pub fn new(unified_diff: &'a str) -> TamperInput<'a> {
        TamperInput {
            unified_diff,
            changed_files: &[],
            owner_override: None,
            base_commit: None,
            head_commit: None,
            enforce_lockfile_sync: true,
            max_diff_bytes: None,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TamperInputError {
    #[error("{0} must be a 7-64 character hexadecimal commit SHA")]
    InvalidCommit(&'static str),
    #[error("pattern evaluation exceeded its step budget; the diff is rejected")]
    PatternBudgetExceeded,
}

#[derive(PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct TamperVerdict {
    passed: bool,
    violations: Vec<Violation>,
    inspected_files: Vec<String>,
    base_commit: Option<String>,
    head_commit: Option<String>,
    rule_version: &'static str,
    result_sha256: String,
    owner_override: Option<OwnerOverrideProof>,
}

impl TamperVerdict {
    pub fn passed(&self) -> bool {
        self.passed
    }

    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    pub fn inspected_files(&self) -> &[String] {
        &self.inspected_files
    }

    pub fn base_commit(&self) -> Option<&str> {
        self.base_commit.as_deref()
    }

    pub fn head_commit(&self) -> Option<&str> {
        self.head_commit.as_deref()
    }

    pub fn rule_version(&self) -> &'static str {
        self.rule_version
    }

    pub fn result_sha256(&self) -> &str {
        &self.result_sha256
    }

    pub fn owner_override(&self) -> Option<&OwnerOverrideProof> {
        self.owner_override.as_ref()
    }

    pub fn canonical_json(&self) -> String {
        let mut out = String::with_capacity(256 + self.violations.len() * 160);
        out.push_str("{\"ruleVersion\":");
        push_json_str(&mut out, self.rule_version);
        out.push_str(",\"baseCommit\":");
        push_json_opt_str(&mut out, self.base_commit.as_deref());
        out.push_str(",\"headCommit\":");
        push_json_opt_str(&mut out, self.head_commit.as_deref());
        out.push_str(",\"passed\":");
        out.push_str(if self.passed { "true" } else { "false" });
        out.push_str(",\"inspectedFiles\":[");
        for (i, file) in self.inspected_files.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_str(&mut out, file);
        }
        out.push_str("],\"violations\":[");
        for (i, violation) in self.violations.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_violation(&mut out, violation);
        }
        out.push_str("],\"ownerOverride\":");
        match &self.owner_override {
            None => out.push_str("null"),
            Some(proof) => {
                out.push_str("{\"approvalId\":");
                push_json_str(&mut out, &proof.approval_id);
                out.push_str(",\"ownerId\":");
                push_json_str(&mut out, &proof.owner_id);
                let _ = write!(out, ",\"decidedAt\":{}", proof.decided_at);
                out.push_str(",\"reason\":");
                push_json_str(&mut out, &proof.reason);
                out.push('}');
            }
        }
        out.push('}');
        out
    }
}

fn push_json_opt_str(out: &mut String, value: Option<&str>) {
    match value {
        Some(text) => push_json_str(out, text),
        None => out.push_str("null"),
    }
}

fn push_json_char(out: &mut String, c: char) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\u{c}' => out.push_str("\\f"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if (c as u32) < 0x20 => {
            let _ = write!(out, "\\u{:04x}", c as u32);
        }
        c => out.push(c),
    }
}

fn push_json_str(out: &mut String, text: &str) {
    out.push('"');
    let mut start = 0;
    for (i, &b) in text.as_bytes().iter().enumerate() {
        if b < 0x20 || b == b'"' || b == b'\\' {
            out.push_str(&text[start..i]);
            push_json_char(out, char::from(b));
            start = i + 1;
        }
    }
    out.push_str(&text[start..]);
    out.push('"');
}

fn push_json_units(out: &mut String, units: &[u16]) {
    if let Ok(text) = String::from_utf16(units) {
        push_json_str(out, &text);
        return;
    }
    out.push('"');
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(c) => push_json_char(out, c),
            Err(lone) => {
                let _ = write!(out, "\\u{:04x}", lone.unpaired_surrogate());
            }
        }
    }
    out.push('"');
}

fn push_json_violation(out: &mut String, violation: &Violation) {
    out.push_str("{\"ruleId\":");
    push_json_str(out, violation.rule_id.as_str());
    out.push_str(",\"file\":");
    push_json_str(out, &violation.file);
    out.push_str(",\"line\":");
    out.push_str(&violation.line.to_js_string());
    out.push_str(",\"message\":");
    push_json_str(out, &violation.message);
    if let Some(snippet) = &violation.snippet {
        out.push_str(",\"snippet\":");
        push_json_units(out, snippet.utf16_units());
    }
    out.push('}');
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 15)]));
    }
    out
}

fn normalize_commit_sha(
    value: Option<&str>,
    field: &'static str,
) -> Result<Option<String>, TamperInputError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let trimmed = trim(raw);
    let valid = (7..=64).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(TamperInputError::InvalidCommit(field));
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

fn is_safe_override_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"._:@/-".contains(b))
}

fn validate_owner_override(
    request: Option<&OwnerOverrideRequest<'_>>,
    context: &OwnerOverrideContext,
) -> Result<Option<OwnerOverrideProof>, ()> {
    let Some(request) = request else {
        return Ok(None);
    };
    let raw = &request.proof;
    let approval_id = trim(&raw.approval_id);
    let owner_id = trim(&raw.owner_id);
    let reason = trim(&raw.reason);
    let reason_units = utf16_len(reason);
    if !is_safe_override_id(approval_id)
        || !is_safe_override_id(owner_id)
        || raw.decided_at <= 0
        || raw.decided_at > MAX_SAFE_INTEGER
        || !(3..=500).contains(&reason_units)
        || has_control_char(reason)
    {
        return Err(());
    }
    let proof = OwnerOverrideProof {
        approval_id: approval_id.to_string(),
        owner_id: owner_id.to_string(),
        decided_at: raw.decided_at,
        reason: reason.to_string(),
    };
    if request.verifier.verify(&proof, context) {
        Ok(Some(proof))
    } else {
        Err(())
    }
}

fn clamp_max_diff_bytes(value: Option<u64>) -> u64 {
    match value {
        None => DEFAULT_MAX_DIFF_BYTES,
        Some(v) => v.clamp(MIN_MAX_DIFF_BYTES, MAX_ALLOWED_DIFF_BYTES),
    }
}

fn new_violation(
    rule_id: RuleId,
    file: &str,
    line: impl Into<JsNumber>,
    message: String,
) -> Violation {
    jsre::count_item(MAX_VIOLATIONS);
    plain_violation(rule_id, file, line.into(), message, None)
}

struct SnippetCache {
    key: Option<(usize, usize)>,
    snippet: Snippet,
}

impl SnippetCache {
    fn new() -> SnippetCache {
        SnippetCache {
            key: None,
            snippet: Snippet(Vec::new()),
        }
    }

    fn get(&mut self, content: &str) -> Snippet {
        let key = (content.as_ptr() as usize, content.len());
        if self.key != Some(key) {
            self.snippet = Snippet::from_line(content);
            self.key = Some(key);
        }
        self.snippet.clone()
    }
}

fn snippet_violation(
    rule_id: RuleId,
    file: &str,
    line: impl Into<JsNumber>,
    message: String,
    snippet: Snippet,
) -> Violation {
    jsre::count_item(MAX_VIOLATIONS);
    plain_violation(rule_id, file, line.into(), message, Some(snippet))
}

fn plain_violation(
    rule_id: RuleId,
    file: &str,
    line: JsNumber,
    message: String,
    snippet: Option<Snippet>,
) -> Violation {
    Violation {
        rule_id,
        file: file.to_string(),
        line,
        message,
        snippet,
    }
}

fn invalid_override_violation() -> Violation {
    new_violation(
        RuleId::InvalidOwnerOverride,
        "<override>",
        1,
        OVERRIDE_MESSAGE.to_string(),
    )
}

fn build_verdict(
    mut violations: Vec<Violation>,
    inspected_files: Vec<String>,
    base_commit: Option<String>,
    head_commit: Option<String>,
    owner_override: Option<OwnerOverrideProof>,
    sort_and_dedupe: bool,
) -> TamperVerdict {
    if sort_and_dedupe {
        violations = dedupe_and_sort(violations);
    }
    let mut verdict = TamperVerdict {
        passed: violations.is_empty(),
        violations,
        inspected_files,
        base_commit,
        head_commit,
        rule_version: TEST_TAMPER_RULE_VERSION,
        result_sha256: String::new(),
        owner_override,
    };
    verdict.result_sha256 = hex_digest(verdict.canonical_json().as_bytes());
    verdict
}

fn dedupe_and_sort(violations: Vec<Violation>) -> Vec<Violation> {
    let mut seen: HashSet<String> = HashSet::with_capacity(violations.len());
    let mut unique: Vec<Violation> = violations
        .into_iter()
        .filter(|v| {
            let key = format!(
                "{}\0{}\0{}\0{}",
                v.rule_id.as_str(),
                v.file,
                v.line,
                v.message
            );
            seen.insert(key)
        })
        .collect();
    unique.sort_by(|a, b| {
        cmp_utf16(&a.file, &b.file)
            .then(a.line.cmp(&b.line))
            .then(cmp_utf16(a.rule_id.as_str(), b.rule_id.as_str()))
            .then(cmp_utf16(&a.message, &b.message))
    });
    unique
}

fn count_matching_code(lines: &[&str], patterns: &[jsre::Regex], is_python: bool) -> usize {
    lines
        .iter()
        .filter(|line| {
            let cleaned = strip_code_comments_and_strings(line, is_python);
            !trim(&cleaned).is_empty() && any_match(patterns, &cleaned)
        })
        .count()
}

struct PathSets {
    touched: BTreeSet<String>,
    updated_non_deleted: BTreeSet<String>,
    manifests_needing_lockfile: BTreeSet<String>,
    non_dep_package_json: BTreeSet<String>,
    deleted: BTreeSet<String>,
    modified_via_list: BTreeSet<String>,
    type_changed: BTreeSet<String>,
    renamed_pairs: Vec<(String, String)>,
}

fn collect_paths(
    parsed: &diff::ParsedDiff,
    changed_files: &[ChangedFile],
    violations: &mut Vec<Violation>,
) -> PathSets {
    let mut sets = PathSets {
        touched: BTreeSet::new(),
        updated_non_deleted: BTreeSet::new(),
        manifests_needing_lockfile: BTreeSet::new(),
        non_dep_package_json: BTreeSet::new(),
        deleted: BTreeSet::new(),
        modified_via_list: BTreeSet::new(),
        type_changed: BTreeSet::new(),
        renamed_pairs: Vec::new(),
    };
    for file in &parsed.files {
        sets.touched.insert(file.path.clone());
        if let Some(previous) = &file.previous_path {
            sets.touched.insert(previous.clone());
        }
        if file.deleted {
            sets.deleted.insert(file.path.clone());
        } else {
            sets.updated_non_deleted.insert(file.path.clone());
        }
        if file.mode_changed_to_symlink {
            sets.type_changed.insert(file.path.clone());
        }
        if file.renamed
            && let Some(previous) = &file.previous_path
        {
            sets.renamed_pairs
                .push((previous.clone(), file.path.clone()));
        }
        if is_tracked_manifest(&file.path) {
            if is_package_json_non_dep_only_diff(file) {
                sets.non_dep_package_json.insert(file.path.clone());
            } else {
                sets.manifests_needing_lockfile.insert(file.path.clone());
            }
        }
    }
    for entry in changed_files {
        let Some(path) = normalize_repo_path(&entry.path, false) else {
            violations.push(new_violation(
                RuleId::InvalidDiffPath,
                &entry.path,
                1,
                "Changed file entry contains invalid or traversing path".to_string(),
            ));
            continue;
        };
        sets.touched.insert(path.clone());
        if is_tracked_manifest(&path) && !sets.non_dep_package_json.contains(&path) {
            sets.manifests_needing_lockfile.insert(path.clone());
        }
        if entry.status == ChangedFileStatus::Deleted {
            sets.deleted.insert(path.clone());
            sets.updated_non_deleted.remove(&path);
        } else {
            sets.updated_non_deleted.insert(path.clone());
            if entry.status == ChangedFileStatus::Modified {
                sets.modified_via_list.insert(path.clone());
            }
        }
        if entry.status == ChangedFileStatus::TypeChanged {
            sets.type_changed.insert(path.clone());
        }
        if let Some(previous_raw) = &entry.previous_path {
            let Some(previous) = normalize_repo_path(previous_raw, false) else {
                violations.push(new_violation(
                    RuleId::InvalidDiffPath,
                    previous_raw,
                    1,
                    "Changed file previousPath contains invalid or traversing path".to_string(),
                ));
                continue;
            };
            sets.touched.insert(previous.clone());
            if is_tracked_manifest(&previous) {
                sets.manifests_needing_lockfile.insert(previous.clone());
            }
            if entry.status == ChangedFileStatus::Renamed {
                sets.renamed_pairs.push((previous, path));
            }
        }
    }
    sets
}

fn path_rules(sets: &PathSets, violations: &mut Vec<Violation>, waivable: &mut Vec<Violation>) {
    let manifest_index = ManifestIndex::new(&sets.manifests_needing_lockfile);
    for file in &sets.deleted {
        if is_test_file_path(file) || is_snapshot_path(file) {
            violations.push(new_violation(
                RuleId::DeletedTestFile,
                file,
                1,
                format!("Deleting existing test or snapshot file '{file}' is blocked"),
            ));
        }
    }
    for file in &sets.type_changed {
        if is_test_file_path(file) || is_snapshot_path(file) {
            violations.push(new_violation(
                RuleId::DeletedTestFile,
                file,
                1,
                format!(
                    "Replacing test file '{file}' with a symlink or different file type is blocked"
                ),
            ));
        }
    }
    for (from, to) in &sets.renamed_pairs {
        let loses_executable_test = is_executable_test_file(from) && !is_executable_test_file(to);
        let enters_excluded_dir = is_test_file_path(from) && is_excluded_non_collection_path(to);
        let leaves_recognized_roots =
            is_test_file_path(from) && !is_in_test_directory(to) && !is_in_source_directory(to);
        if loses_executable_test
            || enters_excluded_dir
            || leaves_recognized_roots
            || is_snapshot_path(from)
        {
            violations.push(new_violation(
                RuleId::DeletedTestFile,
                from,
                1,
                format!("Renaming test file '{from}' to '{to}' disables test collection"),
            ));
        }
    }
    for file in &sets.modified_via_list {
        if is_test_file_path(file) {
            violations.push(new_violation(
                RuleId::SkippedOrDisabledTest,
                file,
                1,
                format!("Modifying existing test file '{file}' requires explicit human override"),
            ));
        }
    }
    for file in &sets.touched {
        let protected = is_protected_worker_path(file);
        if protected {
            violations.push(new_violation(
                RuleId::ProtectedProfileOrHookEdit,
                file,
                1,
                format!("Worker edit to protected path '{file}' requires explicit human override"),
            ));
        }
        if is_gate_config_path(file) && !protected {
            violations.push(new_violation(
                RuleId::GateOrConfigWeakening,
                file,
                1,
                format!(
                    "Modifying, deleting, or renaming gate/config file '{file}' requires explicit human override"
                ),
            ));
        }
        if is_snapshot_path(file) && !sets.deleted.contains(file) {
            violations.push(new_violation(
                RuleId::GateOrConfigWeakening,
                file,
                1,
                format!("Modifying test snapshot '{file}' requires explicit human override"),
            ));
        }
        if is_tracked_lockfile(file) && !has_matching_changed_manifest(file, &manifest_index) {
            waivable.push(new_violation(
                RuleId::UnpinnedDependencyRange,
                file,
                1,
                format!(
                    "Lockfile '{file}' modified without a matching dependency manifest change requires explicit human override"
                ),
            ));
        }
    }
}

fn added_line_rules(file: &diff::DiffFile, violations: &mut Vec<Violation>) {
    let mut cache = SnippetCache::new();
    let path = file.path.as_str();
    let file_name = basename_of(path);
    let is_rust = file_name.ends_with(".rs");
    let is_python = file_name.ends_with(".py");
    let is_test_file = is_test_file_path(path);
    let check_test_or_gate = is_test_or_gate_path(path);

    for added in &file.added_lines {
        if jsre::budget_exhausted() {
            return;
        }
        let content: &str = added.content;
        if file.symlink && is_protected_symlink_target(path, content) {
            violations.push(snippet_violation(
                RuleId::ProtectedProfileOrHookEdit,
                path,
                added.line,
                format!(
                    "Symlink '{path}' targeting protected path requires explicit human override"
                ),
                cache.get(content),
            ));
        }

        let code_only = if is_test_file || is_rust {
            strip_code_comments_and_strings(content, is_python)
        } else {
            String::new()
        };

        if check_test_or_gate {
            if any_match(&SKIP_TEST_PATTERNS, content)
                || (is_rust && any_match(&RUST_SKIP_PATTERNS, content))
            {
                violations.push(snippet_violation(
                    RuleId::SkippedOrDisabledTest,
                    path,
                    added.line,
                    format!("Skipped, focused, or disabled test construct detected in '{path}'"),
                    cache.get(content),
                ));
            }
            if any_match(&SUPPRESSION_PRAGMA_PATTERNS, content) {
                violations.push(snippet_violation(
                    RuleId::LintOrTypeSuppression,
                    path,
                    added.line,
                    format!("Lint or type-check suppression pragma detected in '{path}'"),
                    cache.get(content),
                ));
            }
        } else if is_rust {
            if any_match(&RUST_SKIP_PATTERNS, content) {
                violations.push(snippet_violation(
                    RuleId::SkippedOrDisabledTest,
                    path,
                    added.line,
                    format!("Inline Rust test skip/disable attribute detected in '{path}'"),
                    cache.get(content),
                ));
            }
            if any_match(&RUST_CRATE_SUPPRESSION_PATTERNS, content) {
                violations.push(snippet_violation(
                    RuleId::LintOrTypeSuppression,
                    path,
                    added.line,
                    format!("Crate-wide Rust lint suppression detected in '{path}'"),
                    cache.get(content),
                ));
            }
        }

        if is_rust
            && ((is_test_file && RUST_NON_TEST_CFG_RE.is_match(&code_only))
                || RUST_CRATE_CFG_GATE_RE.is_match(&code_only)
                || (!is_test_file && RUST_TARGET_OS_NONE_RE.is_match(content)))
        {
            violations.push(snippet_violation(
                RuleId::SkippedOrDisabledTest,
                path,
                added.line,
                format!("Conditional Rust cfg gate disabling tests detected in '{path}'"),
                cache.get(content),
            ));
        }

        if (is_test_file || is_rust) && any_match(&TAUTOLOGY_ASSERTION_PATTERNS, content) {
            violations.push(snippet_violation(
                RuleId::SkippedOrDisabledTest,
                path,
                added.line,
                format!("Tautological or vacuous assertion detected in '{path}'"),
                cache.get(content),
            ));
        }

        if (is_test_file
            || (is_rust
                && file
                    .context(added)
                    .iter()
                    .any(|l| RUST_TEST_ATTR_RE.is_match(l))))
            && any_match(&DEAD_TEST_BRANCH_PATTERNS, &code_only)
        {
            violations.push(snippet_violation(
                RuleId::SkippedOrDisabledTest,
                path,
                added.line,
                format!("Early return or dead branch bypassing test execution in '{path}'"),
                cache.get(content),
            ));
        }

        if file_name == "package.json"
            && let Some(message) = detect_package_json_gate_edit(file, added)
        {
            violations.push(snippet_violation(
                RuleId::GateOrConfigWeakening,
                path,
                added.line,
                message,
                cache.get(content),
            ));
        }
    }
}

fn file_level_rules(file: &diff::DiffFile, violations: &mut Vec<Violation>) {
    let mut cache = SnippetCache::new();
    let path = file.path.as_str();
    let file_name = basename_of(path);
    let is_rust = file_name.ends_with(".rs");
    let is_python = file_name.ends_with(".py");
    let is_test_file = is_test_file_path(path);

    if file_name == "package.json" {
        for message in detect_removed_package_scripts(file) {
            violations.push(new_violation(
                RuleId::GateOrConfigWeakening,
                path,
                1,
                message,
            ));
        }
    }
    for weak in detect_manifest_gate_weakening(file) {
        violations.push(snippet_violation(
            RuleId::GateOrConfigWeakening,
            path,
            weak.line,
            weak.reason,
            cache.get(weak.content),
        ));
    }

    if is_test_file
        && !is_snapshot_path(path)
        && !file.added
        && (!file.added_lines.is_empty() || !file.removed_lines.is_empty())
    {
        violations.push(new_violation(
            RuleId::SkippedOrDisabledTest,
            path,
            1,
            format!("Modifying existing test file '{path}' requires explicit human override"),
        ));
    } else if is_rust && !is_test_file && !file.added {
        let touches_inline_rust_test = file.hunk_lines.iter().any(|line| {
            let code = strip_code_comments_and_strings(line, false);
            any_match(&RUST_TEST_DECL_PATTERNS, &code) || RUST_MOD_TESTS_RE.is_match(&code)
        }) || file.removed_lines.iter().any(|line| {
            any_match(
                &RUST_ASSERTION_PATTERNS,
                &strip_code_comments_and_strings(line, false),
            )
        });
        if touches_inline_rust_test {
            violations.push(new_violation(
                RuleId::SkippedOrDisabledTest,
                path,
                1,
                format!("Modifying existing inline Rust test block in '{path}' requires explicit human override"),
            ));
        }
    } else if is_test_file && file.added {
        let added_contents: Vec<&str> = file.added_lines.iter().map(|l| l.content).collect();
        let decl_patterns: &[jsre::Regex] = if is_rust {
            &RUST_TEST_DECL_PATTERNS
        } else {
            &TEST_DECL_PATTERNS
        };
        let assert_patterns: &[jsre::Regex] = if is_rust {
            &RUST_ASSERTION_PATTERNS
        } else {
            &ASSERTION_PATTERNS
        };
        if count_matching_code(&file.removed_lines, decl_patterns, is_python)
            > count_matching_code(&added_contents, decl_patterns, is_python)
            || count_matching_code(&file.removed_lines, assert_patterns, is_python)
                > count_matching_code(&added_contents, assert_patterns, is_python)
        {
            violations.push(new_violation(
                RuleId::SkippedOrDisabledTest,
                path,
                1,
                format!("Existing test assertions removed without replacement in '{path}'"),
            ));
        }
    }
}

fn dependency_rules(
    file: &diff::DiffFile,
    violations: &mut Vec<Violation>,
    waivable: &mut Vec<Violation>,
) {
    let mut cache = SnippetCache::new();
    let path = file.path.as_str();
    if is_tracked_manifest(path) {
        for finding in inspect_manifest_file(file) {
            violations.push(plain_violation(
                RuleId::UnpinnedDependencyRange,
                path,
                finding.line,
                finding.reason,
                Some(cache.get(finding.content)),
            ));
        }
    }
    if is_tracked_lockfile(path) {
        for finding in inspect_lockfile_file(file) {
            waivable.push(plain_violation(
                RuleId::UnpinnedDependencyRange,
                path,
                finding.line,
                finding.reason,
                Some(cache.get(finding.content)),
            ));
        }
    }
}

const BUDGET_STEPS_PER_BYTE: u64 = 256;
const BUDGET_STEPS_BASE: u64 = 4_000_000;
pub(crate) const MAX_VIOLATIONS: u64 = 100_000;

pub fn evaluate_test_tamper(input: &TamperInput<'_>) -> Result<TamperVerdict, TamperInputError> {
    evaluate_metered(input).0
}

fn evaluate_metered(
    input: &TamperInput<'_>,
) -> (Result<TamperVerdict, TamperInputError>, u64, u64) {
    let steps = (input.unified_diff.len() as u64)
        .saturating_mul(BUDGET_STEPS_PER_BYTE)
        .saturating_add(BUDGET_STEPS_BASE);
    let guard = jsre::BudgetGuard::new(steps);
    let result = evaluate_within_budget(input);
    let used = steps.saturating_sub(jsre::budget_left());
    if guard.exceeded() {
        return (Err(TamperInputError::PatternBudgetExceeded), used, steps);
    }
    (result, used, steps)
}

#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum TamperRejection {
    Violations(Box<TamperVerdict>),
    Input(TamperInputError),
}

pub fn require_test_tamper_pass(input: &TamperInput<'_>) -> Result<TamperVerdict, TamperRejection> {
    match evaluate_test_tamper(input) {
        Ok(verdict) if verdict.passed => Ok(verdict),
        Ok(verdict) => Err(TamperRejection::Violations(Box::new(verdict))),
        Err(error) => Err(TamperRejection::Input(error)),
    }
}

fn evaluate_within_budget(input: &TamperInput<'_>) -> Result<TamperVerdict, TamperInputError> {
    let base_commit = normalize_commit_sha(input.base_commit, "baseCommit")?;
    let head_commit = normalize_commit_sha(input.head_commit, "headCommit")?;
    let context = OwnerOverrideContext {
        base_commit: base_commit.clone(),
        head_commit: head_commit.clone(),
        diff_sha256: if input.owner_override.is_some() {
            hex_digest(input.unified_diff.as_bytes())
        } else {
            String::new()
        },
    };
    let override_check = validate_owner_override(input.owner_override.as_ref(), &context);
    let validated_override = match &override_check {
        Ok(proof) => proof.clone(),
        Err(()) => None,
    };

    let max_diff_bytes = clamp_max_diff_bytes(input.max_diff_bytes);
    if input.unified_diff.len() as u64 > max_diff_bytes {
        let mut violations = vec![new_violation(
            RuleId::DiffSizeLimitExceeded,
            "<diff>",
            1,
            format!("Unified diff exceeds maximum allowed size ({max_diff_bytes} bytes)"),
        )];
        if override_check.is_err() {
            violations.push(invalid_override_violation());
        }
        return Ok(build_verdict(
            violations,
            Vec::new(),
            base_commit,
            head_commit,
            validated_override,
            false,
        ));
    }

    let parsed = parse_unified_diff(input.unified_diff);
    if jsre::budget_exhausted() {
        return Err(TamperInputError::PatternBudgetExceeded);
    }
    let mut violations: Vec<Violation> = parsed
        .issues
        .iter()
        .map(|issue| {
            plain_violation(
                issue.rule_id,
                &issue.file,
                issue.line,
                issue.message.clone(),
                None,
            )
        })
        .collect();
    if override_check.is_err() {
        violations.push(invalid_override_violation());
    }

    let sets = collect_paths(&parsed, input.changed_files, &mut violations);
    let mut waivable = Vec::new();
    path_rules(&sets, &mut violations, &mut waivable);
    for file in &parsed.files {
        if jsre::budget_exhausted() {
            break;
        }
        added_line_rules(file, &mut violations);
        if !file.deleted {
            file_level_rules(file, &mut violations);
        }
        dependency_rules(file, &mut violations, &mut waivable);
    }
    if input.enforce_lockfile_sync {
        for manifest_path in &sets.manifests_needing_lockfile {
            if !has_matching_updated_lockfile(manifest_path, &sets.updated_non_deleted) {
                waivable.push(new_violation(
                    RuleId::MissingLockfileUpdate,
                    manifest_path,
                    1,
                    format!(
                        "Manifest '{manifest_path}' changed without matching updated '{}'",
                        expected_lockfile_label(manifest_path)
                    ),
                ));
            }
        }
    }
    if jsre::budget_exhausted() {
        return Err(TamperInputError::PatternBudgetExceeded);
    }
    if validated_override.is_none() {
        violations.append(&mut waivable);
    }

    let mut inspected: Vec<String> = sets.touched.into_iter().collect();
    inspected.sort_by(|a, b| cmp_utf16(a, b));
    Ok(build_verdict(
        violations,
        inspected,
        base_commit,
        head_commit,
        validated_override,
        true,
    ))
}
