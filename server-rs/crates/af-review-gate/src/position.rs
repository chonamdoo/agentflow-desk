use std::path::Path;

use af_diff_text::diff::FileDiff;
use af_diff_text::glob::normalize_posix_path;
use af_diff_text::secret_names::is_forbidden_secret_filename;
use serde::{Deserialize, Serialize};

use crate::manifest::{
    ExcludeReason, HunkRange, ItemDisposition, ManifestItem, ReviewManifest,
    extract_hunks_and_counts,
};
use crate::submission::{Finding, Side, normalize_whitespace};

const MIN_SUBSTRING_SNIPPET_LEN: usize = 12;
const MAX_RELOCATION_DISTANCE: u32 = 25;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PositionOutcome {
    InHunk { path: String, line: u32 },
    InFile { path: String, line: Option<u32> },
    Relocated { path: String, line: u32 },
    Ungrounded { reason: String },
}

impl PositionOutcome {
    pub fn is_grounded(&self) -> bool {
        !matches!(self, Self::Ungrounded { .. })
    }
}

pub fn verify_finding_position(manifest: &ReviewManifest, finding: &Finding) -> PositionOutcome {
    let Some(raw_path) = finding.path.as_deref() else {
        return PositionOutcome::Ungrounded {
            reason: "missing_path".to_string(),
        };
    };
    let path = normalize_posix_path(raw_path);
    if path.is_empty() {
        return PositionOutcome::Ungrounded {
            reason: "missing_path".to_string(),
        };
    }

    let Some(item) = manifest.item_by_path(&path) else {
        return PositionOutcome::Ungrounded {
            reason: "path_not_in_manifest".to_string(),
        };
    };

    verify_finding_in_manifest_item(item, &path, finding)
}

pub fn verify_finding_in_manifest_item(
    item: &ManifestItem,
    resolved_path: &str,
    finding: &Finding,
) -> PositionOutcome {
    match &item.disposition {
        ItemDisposition::Excluded(ExcludeReason::Binary) => {
            return PositionOutcome::Ungrounded {
                reason: "binary_file".to_string(),
            };
        }
        ItemDisposition::Excluded(ExcludeReason::SecretPath) => {
            return PositionOutcome::Ungrounded {
                reason: "secret_path".to_string(),
            };
        }
        _ => {}
    }

    match finding.side {
        Side::Old => verify_old_side_in_hunks(resolved_path, &item.hunks, finding),
        Side::New => verify_new_side_in_hunks(resolved_path, &item.hunks, finding),
    }
}

pub fn verify_finding_in_file_diff(file_diff: &FileDiff, finding: &Finding) -> PositionOutcome {
    let Some(raw_path) = finding.path.as_deref() else {
        return PositionOutcome::Ungrounded {
            reason: "missing_path".to_string(),
        };
    };
    let path = normalize_posix_path(raw_path);
    if path.is_empty() {
        return PositionOutcome::Ungrounded {
            reason: "missing_path".to_string(),
        };
    }
    if file_diff.is_binary {
        return PositionOutcome::Ungrounded {
            reason: "binary_file".to_string(),
        };
    }
    let is_secret = [
        &Some(path.clone()),
        &file_diff.old_path,
        &file_diff.new_path,
    ]
    .into_iter()
    .flatten()
    .any(|p| {
        let norm = normalize_posix_path(p);
        Path::new(&norm)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_forbidden_secret_filename)
    });
    if is_secret {
        return PositionOutcome::Ungrounded {
            reason: "secret_path".to_string(),
        };
    }

    let matches_file = file_diff
        .new_path
        .as_deref()
        .is_some_and(|p| normalize_posix_path(p) == path)
        || file_diff
            .old_path
            .as_deref()
            .is_some_and(|p| normalize_posix_path(p) == path);
    if !matches_file {
        return PositionOutcome::Ungrounded {
            reason: "path_mismatch".to_string(),
        };
    }

    let (hunks, _, _) = extract_hunks_and_counts(file_diff);
    match finding.side {
        Side::Old => verify_old_side_in_hunks(&path, &hunks, finding),
        Side::New => verify_new_side_in_hunks(&path, &hunks, finding),
    }
}

fn verify_old_side_in_hunks(path: &str, hunks: &[HunkRange], finding: &Finding) -> PositionOutcome {
    let Some(raw_snippet) = finding.snippet.as_deref() else {
        return PositionOutcome::Ungrounded {
            reason: "old_side_missing_snippet".to_string(),
        };
    };
    let snippet_lines = split_snippet_lines(raw_snippet);
    if snippet_lines.is_empty() {
        return PositionOutcome::Ungrounded {
            reason: "old_side_missing_snippet".to_string(),
        };
    }

    for hunk in hunks {
        if snippet_matches_removed_lines(&hunk.removed_lines, &snippet_lines) {
            return PositionOutcome::InFile {
                path: path.to_string(),
                line: finding.line,
            };
        }
    }

    PositionOutcome::Ungrounded {
        reason: "old_side_snippet_not_found".to_string(),
    }
}

fn verify_new_side_in_hunks(path: &str, hunks: &[HunkRange], finding: &Finding) -> PositionOutcome {
    let snippet_lines = finding
        .snippet
        .as_deref()
        .map(split_snippet_lines)
        .filter(|lines| !lines.is_empty());

    let has_indexed_lines = hunks.iter().any(|h| !h.new_lines.is_empty());

    if let Some(line) = finding.line {
        let in_hunk = hunks.iter().any(|h| h.contains_new_line(line));
        if in_hunk {
            if let Some(ref snip_lines) = snippet_lines
                && has_indexed_lines
            {
                if snippet_matches_new_lines_at(hunks, line, snip_lines) {
                    return PositionOutcome::InHunk {
                        path: path.to_string(),
                        line,
                    };
                }
                if let Some(relocated) = find_relocated_line(hunks, snip_lines, Some(line)) {
                    return PositionOutcome::Relocated {
                        path: path.to_string(),
                        line: relocated,
                    };
                }
                return PositionOutcome::Ungrounded {
                    reason: "snippet_mismatch_in_hunk".to_string(),
                };
            }
            return PositionOutcome::InHunk {
                path: path.to_string(),
                line,
            };
        }

        if let Some(ref snip_lines) = snippet_lines
            && has_indexed_lines
            && let Some(relocated) = find_relocated_line(hunks, snip_lines, Some(line))
        {
            return PositionOutcome::Relocated {
                path: path.to_string(),
                line: relocated,
            };
        }

        return PositionOutcome::Ungrounded {
            reason: "line_outside_hunk".to_string(),
        };
    }

    if let Some(ref snip_lines) = snippet_lines
        && has_indexed_lines
        && let Some(relocated) = find_relocated_line(hunks, snip_lines, None)
    {
        return PositionOutcome::Relocated {
            path: path.to_string(),
            line: relocated,
        };
    }

    PositionOutcome::Ungrounded {
        reason: "missing_line".to_string(),
    }
}

fn split_snippet_lines(raw_snippet: &str) -> Vec<String> {
    let mut lines: Vec<String> = raw_snippet.lines().map(normalize_whitespace).collect();
    while lines.first().is_some_and(String::is_empty) {
        lines.remove(0);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

fn line_matches_single_snippet(line_text: &str, norm_snippet: &str) -> bool {
    let norm_line = normalize_whitespace(line_text);
    if norm_snippet.is_empty() {
        return norm_line.is_empty();
    }
    if norm_line.is_empty() {
        return false;
    }
    if norm_line == norm_snippet {
        return true;
    }
    norm_snippet.len() >= MIN_SUBSTRING_SNIPPET_LEN && norm_line.contains(norm_snippet)
}

fn snippet_matches_removed_lines(removed_lines: &[String], snippet_lines: &[String]) -> bool {
    if snippet_lines.is_empty() || removed_lines.len() < snippet_lines.len() {
        return false;
    }
    if snippet_lines.len() == 1 {
        let target = &snippet_lines[0];
        return removed_lines
            .iter()
            .any(|line| line_matches_single_snippet(line, target));
    }
    removed_lines.windows(snippet_lines.len()).any(|window| {
        window
            .iter()
            .zip(snippet_lines.iter())
            .all(|(actual, expected)| line_matches_single_snippet(actual, expected))
    })
}

fn snippet_matches_new_lines_at(hunks: &[HunkRange], line: u32, snippet_lines: &[String]) -> bool {
    let k = snippet_lines.len();
    if k == 0 {
        return false;
    }
    for hunk in hunks {
        if hunk.new_lines.len() < k {
            continue;
        }
        for idx in 0..=hunk.new_lines.len() - k {
            if hunk.new_lines[idx].line_no != line {
                continue;
            }
            if window_matches_new_lines(&hunk.new_lines[idx..idx + k], snippet_lines) {
                return true;
            }
        }
    }
    false
}

fn window_matches_new_lines(
    window: &[crate::manifest::NumberedLine],
    snippet_lines: &[String],
) -> bool {
    if window.len() != snippet_lines.len() || window.is_empty() {
        return false;
    }
    let start_line = window[0].line_no;
    for (offset, (entry, expected)) in window.iter().zip(snippet_lines.iter()).enumerate() {
        let expected_line = start_line.saturating_add(u32::try_from(offset).unwrap_or(u32::MAX));
        if entry.line_no != expected_line {
            return false;
        }
        if !line_matches_single_snippet(&entry.text, expected) {
            return false;
        }
    }
    true
}

fn find_relocated_line(
    hunks: &[HunkRange],
    snippet_lines: &[String],
    hint_line: Option<u32>,
) -> Option<u32> {
    let k = snippet_lines.len();
    if k == 0 {
        return None;
    }
    let mut matches = Vec::new();
    for hunk in hunks {
        if hunk.new_lines.len() < k {
            continue;
        }
        for idx in 0..=hunk.new_lines.len() - k {
            let window = &hunk.new_lines[idx..idx + k];
            let candidate_line = window[0].line_no;
            if let Some(hint) = hint_line
                && candidate_line.abs_diff(hint) > MAX_RELOCATION_DISTANCE
            {
                continue;
            }
            if window_matches_new_lines(window, snippet_lines) {
                matches.push(candidate_line);
            }
        }
    }
    if matches.len() == 1 {
        Some(matches[0])
    } else {
        None
    }
}
