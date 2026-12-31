use std::collections::BTreeSet;
use std::path::Path;

use af_diff_text::diff::{FileDiff, FileStatus, HunkLine, parse_unified_diff};
use af_diff_text::glob::normalize_posix_path;
use af_diff_text::secret_names::is_forbidden_secret_filename;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::policy::{GatePolicy, is_builtin_generated_path, is_lockfile_path};
use crate::sha256_hex;

pub const MANIFEST_SCHEMA: &str = "af-review-gate/1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffIntegrity {
    Complete,
    Truncated,
    CountMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberedLine {
    pub line_no: u32,
    pub text: String,
    pub is_added: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HunkRange {
    pub new_start: u32,
    pub new_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_lines: Vec<NumberedLine>,
}

impl HunkRange {
    pub fn contains_new_line(&self, line: u32) -> bool {
        if !self.new_lines.is_empty() {
            return self.new_lines.iter().any(|entry| entry.line_no == line);
        }
        self.new_count > 0
            && line >= self.new_start
            && line < self.new_start.saturating_add(self.new_count)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "glob", rename_all = "snake_case")]
pub enum ExcludeReason {
    Binary,
    Lockfile,
    Generated,
    PolicyGlob(String),
    SecretPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
pub enum ItemDisposition {
    Reviewable,
    Excluded(ExcludeReason),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestItem {
    pub path: String,
    pub old_path: Option<String>,
    #[serde(with = "file_status_serde")]
    pub status: FileStatus,
    pub disposition: ItemDisposition,
    pub hunks: Vec<HunkRange>,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewManifest {
    pub schema: String,
    pub base_sha: String,
    pub head_sha: String,
    pub range_base_sha: String,
    pub round: u8,
    pub policy_sha256: String,
    pub diff_sha256: String,
    pub integrity: DiffIntegrity,
    pub items: Vec<ManifestItem>,
    pub policy_paths_touched: Vec<String>,
}

impl ReviewManifest {
    pub fn canonical_sha256(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }

    pub fn reviewable_paths(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| matches!(item.disposition, ItemDisposition::Reviewable))
            .map(|item| item.path.as_str())
            .collect()
    }

    pub fn secret_excluded_paths(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| {
                matches!(
                    item.disposition,
                    ItemDisposition::Excluded(ExcludeReason::SecretPath)
                )
            })
            .map(|item| item.path.as_str())
            .collect()
    }

    pub fn item_by_path(&self, path: &str) -> Option<&ManifestItem> {
        let norm = normalize_posix_path(path);
        self.items.iter().find(|item| {
            item.path == norm || item.old_path.as_deref().is_some_and(|old| old == norm)
        })
    }
}

pub struct ManifestBuildInput<'a> {
    pub base_sha: &'a str,
    pub head_sha: &'a str,
    pub range_base_sha: &'a str,
    pub round: u8,
    pub diff_text: &'a str,
    pub expected_paths: Option<&'a [String]>,
    pub diff_truncated: bool,
    pub policy: &'a GatePolicy,
    pub policy_sha256: Option<&'a str>,
}

pub fn build_manifest(input: &ManifestBuildInput<'_>) -> ReviewManifest {
    let parsed_files = parse_unified_diff(input.diff_text);
    let truncated_in_text = detect_truncated_diff(input.diff_text);

    let mut items = Vec::with_capacity(parsed_files.len());
    let mut policy_touched_set = BTreeSet::new();
    let mut parsed_paths = BTreeSet::new();

    for file_diff in &parsed_files {
        let Some(raw_target) = file_diff.target_path() else {
            continue;
        };
        let path = normalize_posix_path(raw_target);
        if path.is_empty() {
            continue;
        }
        let old_path = file_diff
            .old_path
            .as_deref()
            .map(normalize_posix_path)
            .filter(|old| !old.is_empty() && old != &path);

        parsed_paths.insert(path.clone());

        if input.policy.is_policy_path(&path) {
            policy_touched_set.insert(path.clone());
        }
        if let Some(old) = old_path.as_deref()
            && input.policy.is_policy_path(old)
        {
            policy_touched_set.insert(old.to_string());
        }

        let disposition = classify_disposition(file_diff, &path, old_path.as_deref(), input.policy);
        let (hunks, added, removed) = if matches!(
            disposition,
            ItemDisposition::Excluded(ExcludeReason::SecretPath)
        ) {
            let (added, removed) = count_diff_lines(file_diff);
            (Vec::new(), added, removed)
        } else {
            extract_hunks_and_counts(file_diff)
        };

        items.push(ManifestItem {
            path,
            old_path,
            status: file_diff.status,
            disposition,
            hunks,
            added,
            removed,
        });
    }

    items.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.old_path.cmp(&b.old_path))
    });

    let integrity = if input.diff_truncated || truncated_in_text {
        DiffIntegrity::Truncated
    } else if let Some(expected) = input.expected_paths {
        let expected_set: BTreeSet<String> = expected
            .iter()
            .map(|p| normalize_posix_path(p))
            .filter(|p| !p.is_empty())
            .collect();
        if expected_set == parsed_paths {
            DiffIntegrity::Complete
        } else {
            DiffIntegrity::CountMismatch
        }
    } else {
        DiffIntegrity::Complete
    };

    let policy_sha256 = input
        .policy_sha256
        .map(ToString::to_string)
        .unwrap_or_else(|| input.policy.canonical_sha256());

    ReviewManifest {
        schema: MANIFEST_SCHEMA.to_string(),
        base_sha: input.base_sha.to_string(),
        head_sha: input.head_sha.to_string(),
        range_base_sha: input.range_base_sha.to_string(),
        round: input.round,
        policy_sha256,
        diff_sha256: sha256_hex(input.diff_text.as_bytes()),
        integrity,
        items,
        policy_paths_touched: policy_touched_set.into_iter().collect(),
    }
}

pub fn extract_hunks_and_counts(file_diff: &FileDiff) -> (Vec<HunkRange>, u32, u32) {
    let mut hunks = Vec::with_capacity(file_diff.hunks.len());
    let mut added = 0u32;
    let mut removed = 0u32;

    for hunk in &file_diff.hunks {
        let mut removed_lines = Vec::new();
        let mut new_lines = Vec::new();
        for line in &hunk.lines {
            match line {
                HunkLine::Added { line_no, text } => {
                    added = added.saturating_add(1);
                    new_lines.push(NumberedLine {
                        line_no: u32::try_from(*line_no).unwrap_or(u32::MAX),
                        text: text.clone(),
                        is_added: true,
                    });
                }
                HunkLine::Context { line_no, text } => {
                    new_lines.push(NumberedLine {
                        line_no: u32::try_from(*line_no).unwrap_or(u32::MAX),
                        text: text.clone(),
                        is_added: false,
                    });
                }
                HunkLine::Removed { text } => {
                    removed = removed.saturating_add(1);
                    removed_lines.push(text.clone());
                }
            }
        }
        hunks.push(HunkRange {
            new_start: u32::try_from(hunk.new_start).unwrap_or(u32::MAX),
            new_count: u32::try_from(hunk.new_count).unwrap_or(u32::MAX),
            removed_lines,
            new_lines,
        });
    }

    (hunks, added, removed)
}

fn count_diff_lines(file_diff: &FileDiff) -> (u32, u32) {
    let mut added = 0u32;
    let mut removed = 0u32;
    for hunk in &file_diff.hunks {
        for line in &hunk.lines {
            match line {
                HunkLine::Added { .. } => added = added.saturating_add(1),
                HunkLine::Removed { .. } => removed = removed.saturating_add(1),
                HunkLine::Context { .. } => {}
            }
        }
    }
    (added, removed)
}

fn classify_disposition(
    file_diff: &FileDiff,
    path: &str,
    old_path: Option<&str>,
    policy: &GatePolicy,
) -> ItemDisposition {
    if is_secret_path(path) || old_path.is_some_and(is_secret_path) {
        return ItemDisposition::Excluded(ExcludeReason::SecretPath);
    }

    if file_diff.is_binary {
        return ItemDisposition::Excluded(ExcludeReason::Binary);
    }

    if policy.is_always_reviewable(path)
        || old_path.is_some_and(|old| policy.is_always_reviewable(old))
    {
        return ItemDisposition::Reviewable;
    }

    if let Some(matched_glob) = policy.matching_exclude_glob(path) {
        if is_lockfile_path(path) {
            return ItemDisposition::Excluded(ExcludeReason::Lockfile);
        }
        if is_builtin_generated_path(path) {
            return ItemDisposition::Excluded(ExcludeReason::Generated);
        }
        return ItemDisposition::Excluded(ExcludeReason::PolicyGlob(matched_glob.to_string()));
    }

    ItemDisposition::Reviewable
}

fn is_secret_path(path: &str) -> bool {
    let norm = normalize_posix_path(path);
    let Some(file_name) = Path::new(&norm).file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    is_forbidden_secret_filename(file_name)
}

pub fn detect_truncated_diff(diff_text: &str) -> bool {
    let mut in_hunk = false;
    let mut remaining_old = 0usize;
    let mut remaining_new = 0usize;
    let mut saw_minus_header = false;
    let mut expect_hunk = false;
    let mut is_binary_file = false;

    let trimmed_eof = diff_text.strip_suffix('\n').unwrap_or(diff_text);
    for raw_line in trimmed_eof.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if line.starts_with("diff --git ") {
            if (in_hunk && (remaining_old > 0 || remaining_new > 0))
                || ((saw_minus_header || expect_hunk) && !is_binary_file)
            {
                return true;
            }
            in_hunk = false;
            remaining_old = 0;
            remaining_new = 0;
            saw_minus_header = false;
            expect_hunk = false;
            is_binary_file = false;
            continue;
        }

        if in_hunk && (remaining_old > 0 || remaining_new > 0) {
            if line.starts_with('+') {
                if remaining_new == 0 {
                    return true;
                }
                remaining_new -= 1;
                if remaining_old == 0 && remaining_new == 0 {
                    in_hunk = false;
                }
                continue;
            }
            if line.starts_with('-') {
                if remaining_old == 0 {
                    return true;
                }
                remaining_old -= 1;
                if remaining_old == 0 && remaining_new == 0 {
                    in_hunk = false;
                }
                continue;
            }
            if line.starts_with(' ') {
                if remaining_old == 0 || remaining_new == 0 {
                    return true;
                }
                remaining_old -= 1;
                remaining_new -= 1;
                if remaining_old == 0 && remaining_new == 0 {
                    in_hunk = false;
                }
                continue;
            }
            if line.starts_with("\\ No newline at end of file") {
                continue;
            }
            if line.is_empty() && remaining_old > 0 && remaining_new > 0 {
                remaining_old -= 1;
                remaining_new -= 1;
                if remaining_old == 0 && remaining_new == 0 {
                    in_hunk = false;
                }
                continue;
            }
            return true;
        }

        if line.starts_with("Binary files ") && line.ends_with(" differ") {
            is_binary_file = true;
            saw_minus_header = false;
            expect_hunk = false;
            continue;
        }
        if line == "GIT binary patch" {
            is_binary_file = true;
            saw_minus_header = false;
            expect_hunk = false;
            continue;
        }
        if line.starts_with("--- ") {
            if (saw_minus_header || expect_hunk) && !is_binary_file {
                return true;
            }
            saw_minus_header = true;
            continue;
        }
        if line.starts_with("+++ ") {
            saw_minus_header = false;
            expect_hunk = true;
            continue;
        }
        if line.starts_with("@@ ") {
            let Some((old_count, new_count)) = parse_hunk_counts(line) else {
                return true;
            };
            expect_hunk = false;
            in_hunk = old_count > 0 || new_count > 0;
            remaining_old = old_count;
            remaining_new = new_count;
            continue;
        }

        let trimmed = line.trim();
        if trimmed == "[truncated]" || trimmed.starts_with("... (diff truncated") {
            return true;
        }
    }

    (in_hunk && (remaining_old > 0 || remaining_new > 0))
        || ((saw_minus_header || expect_hunk) && !is_binary_file)
}

fn parse_hunk_counts(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let header = &rest[..end];
    let mut parts = header.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_count = match old_part.split_once(',') {
        Some((_, count)) => count.parse::<usize>().ok()?,
        None => 1,
    };
    let new_count = match new_part.split_once(',') {
        Some((_, count)) => count.parse::<usize>().ok()?,
        None => 1,
    };
    Some((old_count, new_count))
}

mod file_status_serde {
    use super::*;

    pub fn serialize<S>(status: &FileStatus, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let label = match status {
            FileStatus::Added => "added",
            FileStatus::Modified => "modified",
            FileStatus::Deleted => "deleted",
            FileStatus::Renamed => "renamed",
        };
        serializer.serialize_str(label)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<FileStatus, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.as_str() {
            "added" => Ok(FileStatus::Added),
            "modified" => Ok(FileStatus::Modified),
            "deleted" => Ok(FileStatus::Deleted),
            "renamed" => Ok(FileStatus::Renamed),
            other => Err(serde::de::Error::custom(format!(
                "unknown file status: {other}"
            ))),
        }
    }
}
