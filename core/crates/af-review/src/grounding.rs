use std::collections::BTreeSet;

use af_core::record::ReviewGrounding;

use crate::diff_index::{DiffFile, DiffIndex, FileStatus, HunkLine};
use crate::parse::{Finding, FindingSeverity};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroundingStatus {
    GroundedInHunk,
    GroundedInFile,
    Relocated {
        original_path: String,
        original_line: u64,
        relocated_path: String,
        relocated_line: u64,
    },
    Ungrounded {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundedFinding {
    pub id: String,
    pub severity: FindingSeverity,
    pub path: String,
    pub line: u64,
    pub status: GroundingStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundingReport {
    pub findings: Vec<GroundedFinding>,
    pub grounded: u64,
    pub relocated: u64,
    pub ungrounded: u64,
}

impl GroundingReport {
    pub fn to_record(&self, contradiction_overridden: bool) -> ReviewGrounding {
        ReviewGrounding {
            findings_total: self.findings.len() as u64,
            findings_grounded: self.grounded,
            findings_relocated: self.relocated,
            findings_ungrounded: self.ungrounded,
            contradiction_overridden,
        }
    }
}

fn sanitize_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches('`')
        .trim_start_matches("./")
        .replace('\\', "/");
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.starts_with('/') {
        return None;
    }
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    Some(trimmed)
}

fn normalize_lines(text: &str, strip_blanks: bool) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split('\n')
        .map(|l| l.trim_end().to_owned())
        .filter(|l| !strip_blanks || !l.trim().is_empty())
        .collect()
}

fn find_subsequences(haystack: &[(u64, String)], needle: &[String]) -> Vec<u64> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for win in haystack.windows(needle.len()) {
        if win
            .iter()
            .zip(needle.iter())
            .all(|((_, h), n)| h.trim() == n.trim())
        {
            out.push(win[0].0);
        }
    }
    out
}

fn match_snippet_lines_in_new_hunks(
    file: &DiffFile,
    snippet: &str,
    strip_blanks: bool,
) -> Vec<u64> {
    let needle = normalize_lines(snippet, strip_blanks);
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for hunk in &file.hunks {
        let mut lines: Vec<(u64, String)> = Vec::new();
        for line in &hunk.lines {
            match line {
                HunkLine::Context { new_line, text, .. } | HunkLine::Added { new_line, text } => {
                    let norm = text.trim_end().to_owned();
                    if !strip_blanks || !norm.trim().is_empty() {
                        lines.push((*new_line, norm));
                    }
                }
                HunkLine::Deleted { .. } => {}
            }
        }
        hits.extend(find_subsequences(&lines, &needle));
    }
    hits
}

fn match_snippet_lines_in_old_hunks(
    file: &DiffFile,
    snippet: &str,
    strip_blanks: bool,
) -> Vec<u64> {
    let needle = normalize_lines(snippet, strip_blanks);
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for hunk in &file.hunks {
        let mut lines: Vec<(u64, String)> = Vec::new();
        for line in &hunk.lines {
            match line {
                HunkLine::Context { old_line, text, .. } | HunkLine::Deleted { old_line, text } => {
                    let norm = text.trim_end().to_owned();
                    if !strip_blanks || !norm.trim().is_empty() {
                        lines.push((*old_line, norm));
                    }
                }
                HunkLine::Added { .. } => {}
            }
        }
        hits.extend(find_subsequences(&lines, &needle));
    }
    hits
}

fn match_snippet_lines_in_file(content: &str, snippet: &str, strip_blanks: bool) -> Vec<u64> {
    let needle = normalize_lines(snippet, strip_blanks);
    if needle.is_empty() {
        return Vec::new();
    }
    let lines: Vec<(u64, String)> = content
        .replace("\r\n", "\n")
        .split('\n')
        .enumerate()
        .map(|(i, l)| ((i as u64) + 1, l.trim_end().to_owned()))
        .filter(|(_, l)| !strip_blanks || !l.trim().is_empty())
        .collect();
    find_subsequences(&lines, &needle)
}

fn match_snippet_in_new_hunks(file: &DiffFile, snippet: &str, strip_blanks: bool) -> Option<u64> {
    match_snippet_lines_in_new_hunks(file, snippet, strip_blanks)
        .into_iter()
        .next()
}

fn match_snippet_in_old_hunks(file: &DiffFile, snippet: &str, strip_blanks: bool) -> Option<u64> {
    match_snippet_lines_in_old_hunks(file, snippet, strip_blanks)
        .into_iter()
        .next()
}

fn match_snippet_in_file(content: &str, snippet: &str, strip_blanks: bool) -> Option<u64> {
    match_snippet_lines_in_file(content, snippet, strip_blanks)
        .into_iter()
        .next()
}

fn candidate_relocation_lines(
    candidate: &DiffFile,
    snippet: &str,
    read_file: &impl Fn(&str) -> Option<String>,
) -> Vec<u64> {
    for hits in [
        match_snippet_lines_in_new_hunks(candidate, snippet, false),
        match_snippet_lines_in_new_hunks(candidate, snippet, true),
        match_snippet_lines_in_old_hunks(candidate, snippet, false),
        match_snippet_lines_in_old_hunks(candidate, snippet, true),
    ] {
        if !hits.is_empty() {
            return hits;
        }
    }
    let Some(text) = read_file(&candidate.path) else {
        return Vec::new();
    };
    let exact = match_snippet_lines_in_file(&text, snippet, false);
    if !exact.is_empty() {
        return exact;
    }
    match_snippet_lines_in_file(&text, snippet, true)
}

fn line_in_file_hunks(file: &DiffFile, line: u64) -> bool {
    if file.status == FileStatus::Deleted {
        file.hunks.iter().any(|h| h.contains_old_line(line))
    } else {
        file.hunks
            .iter()
            .any(|h| h.contains_new_line(line) || h.contains_old_line(line))
    }
}

fn relocate_across_files(
    index: &DiffIndex,
    skip_path: &str,
    snippet: &str,
    read_file: &impl Fn(&str) -> Option<String>,
) -> Result<(String, u64), &'static str> {
    let mut hits: BTreeSet<(String, u64)> = BTreeSet::new();
    for candidate in &index.reviewable {
        if candidate.path == skip_path {
            continue;
        }
        for ln in candidate_relocation_lines(candidate, snippet, read_file) {
            hits.insert((candidate.path.clone(), ln));
            if hits.len() > 1 {
                return Err("ambiguous_relocation");
            }
        }
    }
    if hits.len() == 1 {
        let (path, line) = hits.into_iter().next().expect("single hit");
        Ok((path, line))
    } else {
        Err("snippet_not_found")
    }
}

pub fn ground_findings(
    findings: &[Finding],
    index: &DiffIndex,
    read_file: impl Fn(&str) -> Option<String>,
) -> GroundingReport {
    let mut out = Vec::with_capacity(findings.len());
    let mut grounded = 0u64;
    let mut relocated = 0u64;
    let mut ungrounded = 0u64;

    for f in findings {
        let Some(norm_path) = sanitize_rel_path(&f.path) else {
            ungrounded += 1;
            out.push(GroundedFinding {
                id: f.id.clone(),
                severity: f.severity,
                path: f.path.clone(),
                line: f.line,
                status: GroundingStatus::Ungrounded {
                    reason: "invalid_path".to_owned(),
                },
            });
            continue;
        };

        let diff_file = index.find(&norm_path);
        let snippet = f
            .snippet
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (final_path, final_line, status) = if let Some(snip) = snippet {
            if let Some(df) = diff_file {
                if let Some(ln) = match_snippet_in_new_hunks(df, snip, false)
                    .or_else(|| match_snippet_in_new_hunks(df, snip, true))
                    .or_else(|| match_snippet_in_old_hunks(df, snip, false))
                    .or_else(|| match_snippet_in_old_hunks(df, snip, true))
                {
                    (df.path.clone(), ln, GroundingStatus::GroundedInHunk)
                } else if let Some(content) = read_file(&df.path)
                    && let Some(ln) = match_snippet_in_file(&content, snip, false)
                        .or_else(|| match_snippet_in_file(&content, snip, true))
                {
                    (df.path.clone(), ln, GroundingStatus::GroundedInFile)
                } else {
                    match relocate_across_files(index, &df.path, snip, &read_file) {
                        Ok((rp, rl)) => (
                            rp.clone(),
                            rl,
                            GroundingStatus::Relocated {
                                original_path: norm_path.clone(),
                                original_line: f.line,
                                relocated_path: rp,
                                relocated_line: rl,
                            },
                        ),
                        Err(reason) => (
                            norm_path.clone(),
                            f.line,
                            GroundingStatus::Ungrounded {
                                reason: reason.to_owned(),
                            },
                        ),
                    }
                }
            } else if let Some(content) = read_file(&norm_path)
                && let Some(ln) = match_snippet_in_file(&content, snip, false)
                    .or_else(|| match_snippet_in_file(&content, snip, true))
            {
                (norm_path.clone(), ln, GroundingStatus::GroundedInFile)
            } else {
                match relocate_across_files(index, &norm_path, snip, &read_file) {
                    Ok((rp, rl)) => (
                        rp.clone(),
                        rl,
                        GroundingStatus::Relocated {
                            original_path: norm_path.clone(),
                            original_line: f.line,
                            relocated_path: rp,
                            relocated_line: rl,
                        },
                    ),
                    Err(reason) => (
                        norm_path.clone(),
                        f.line,
                        GroundingStatus::Ungrounded {
                            reason: reason.to_owned(),
                        },
                    ),
                }
            }
        } else if let Some(df) = diff_file {
            if line_in_file_hunks(df, f.line) {
                (df.path.clone(), f.line, GroundingStatus::GroundedInHunk)
            } else if let Some(content) = read_file(&df.path) {
                let count = content.lines().count() as u64;
                if f.line >= 1 && f.line <= count {
                    (df.path.clone(), f.line, GroundingStatus::GroundedInFile)
                } else {
                    (
                        df.path.clone(),
                        f.line,
                        GroundingStatus::Ungrounded {
                            reason: "line_out_of_range".to_owned(),
                        },
                    )
                }
            } else {
                (
                    df.path.clone(),
                    f.line,
                    GroundingStatus::Ungrounded {
                        reason: "line_out_of_hunk".to_owned(),
                    },
                )
            }
        } else if let Some(content) = read_file(&norm_path) {
            let count = content.lines().count() as u64;
            if f.line >= 1 && f.line <= count {
                (norm_path.clone(), f.line, GroundingStatus::GroundedInFile)
            } else {
                (
                    norm_path.clone(),
                    f.line,
                    GroundingStatus::Ungrounded {
                        reason: "line_out_of_range".to_owned(),
                    },
                )
            }
        } else {
            (
                norm_path.clone(),
                f.line,
                GroundingStatus::Ungrounded {
                    reason: "file_not_found".to_owned(),
                },
            )
        };

        match &status {
            GroundingStatus::GroundedInHunk | GroundingStatus::GroundedInFile => grounded += 1,
            GroundingStatus::Relocated { .. } => relocated += 1,
            GroundingStatus::Ungrounded { .. } => ungrounded += 1,
        }
        out.push(GroundedFinding {
            id: f.id.clone(),
            severity: f.severity,
            path: final_path,
            line: final_line,
            status,
        });
    }

    GroundingReport {
        findings: out,
        grounded,
        relocated,
        ungrounded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "\
diff --git a/src/auth.rs b/src/auth.rs
--- a/src/auth.rs
+++ b/src/auth.rs
@@ -10,3 +10,5 @@ fn verify() {
     let token = read_header();
-    let legacy = parse_old(token);
+    let parsed = parse_token(token).unwrap();
+
+    check_claims(&parsed);
     Ok(())
diff --git a/src/billing.rs b/src/billing.rs
--- a/src/billing.rs
+++ b/src/billing.rs
@@ -20,2 +20,3 @@ fn charge() {
     let amt = load_amount();
+    let dup = shared_call();
     commit(amt);
diff --git a/src/orders.rs b/src/orders.rs
--- a/src/orders.rs
+++ b/src/orders.rs
@@ -30,2 +30,3 @@ fn place() {
     let id = next_id();
+    let dup = shared_call();
     save(id);
";

    fn finding(id: &str, path: &str, line: u64, snippet: Option<&str>) -> Finding {
        Finding {
            id: id.to_owned(),
            severity: FindingSeverity::MustFix,
            path: path.to_owned(),
            line,
            message: "issue".to_owned(),
            snippet: snippet.map(str::to_owned),
        }
    }

    #[test]
    fn grounds_in_hunk_old_hunk_blank_normalized_and_file_context() {
        let idx = DiffIndex::parse(DIFF, &[]);
        let findings = vec![
            finding("F1", "src/auth.rs", 11, None),
            finding(
                "F2",
                "src/auth.rs",
                11,
                Some("let parsed = parse_token(token).unwrap();\ncheck_claims(&parsed);"),
            ),
            finding(
                "F3",
                "src/auth.rs",
                11,
                Some("let legacy = parse_old(token);"),
            ),
            finding("F4", "src/auth.rs", 2, None),
        ];
        let report = ground_findings(&findings, &idx, |p| match p {
            "src/auth.rs" => Some("line1\nline2\nline3\n".to_owned()),
            _ => None,
        });
        assert_eq!(report.grounded, 4);
        assert_eq!(report.relocated, 0);
        assert_eq!(report.ungrounded, 0);
        assert_eq!(report.findings[0].status, GroundingStatus::GroundedInHunk);
        assert_eq!(report.findings[1].status, GroundingStatus::GroundedInHunk);
        assert_eq!(report.findings[2].status, GroundingStatus::GroundedInHunk);
        assert_eq!(report.findings[3].status, GroundingStatus::GroundedInFile);
    }

    #[test]
    fn relocates_unique_cross_file_hit_and_declines_ambiguous_or_traversal() {
        let idx = DiffIndex::parse(DIFF, &[]);
        let findings = vec![
            finding(
                "F1",
                "src/orders.rs",
                1,
                Some("let parsed = parse_token(token).unwrap();"),
            ),
            finding("F2", "src/auth.rs", 1, Some("let dup = shared_call();")),
            finding("F3", "../etc/passwd", 1, None),
            finding("F4", "/etc/passwd", 1, None),
            finding("F5", "src/missing.rs", 99, None),
        ];
        let report = ground_findings(&findings, &idx, |_| None);
        assert_eq!(report.relocated, 1);
        assert_eq!(report.ungrounded, 4);
        assert_eq!(
            report.findings[0].status,
            GroundingStatus::Relocated {
                original_path: "src/orders.rs".to_owned(),
                original_line: 1,
                relocated_path: "src/auth.rs".to_owned(),
                relocated_line: 11,
            }
        );
        assert_eq!(
            report.findings[1].status,
            GroundingStatus::Ungrounded {
                reason: "ambiguous_relocation".to_owned(),
            }
        );
        assert_eq!(
            report.findings[2].status,
            GroundingStatus::Ungrounded {
                reason: "invalid_path".to_owned(),
            }
        );
        assert_eq!(
            report.findings[3].status,
            GroundingStatus::Ungrounded {
                reason: "invalid_path".to_owned(),
            }
        );
        assert_eq!(
            report.findings[4].status,
            GroundingStatus::Ungrounded {
                reason: "file_not_found".to_owned(),
            }
        );
    }

    #[test]
    fn relocation_rejects_intra_file_duplicate_hits_across_hunks_within_hunk_and_in_file() {
        let multi_hunk_diff = "\
diff --git a/src/caller.rs b/src/caller.rs
--- a/src/caller.rs
+++ b/src/caller.rs
@@ -1,2 +1,3 @@ fn a() {
     let x = 1;
+    let unique = only_here();
     x
diff --git a/src/target.rs b/src/target.rs
--- a/src/target.rs
+++ b/src/target.rs
@@ -10,2 +10,3 @@ fn first() {
     start();
+    let repeated = same_call();
     end();
@@ -50,2 +51,3 @@ fn second() {
     start();
+    let repeated = same_call();
     end();
@@ -90,2 +92,4 @@ fn third() {
     start();
+    let twice = inline_dup();
+    let twice = inline_dup();
     end();
";
        let idx = DiffIndex::parse(multi_hunk_diff, &[]);
        let findings = vec![
            finding(
                "F1",
                "src/caller.rs",
                1,
                Some("let repeated = same_call();"),
            ),
            finding("F2", "src/caller.rs", 1, Some("let twice = inline_dup();")),
            finding(
                "F3",
                "src/caller.rs",
                1,
                Some("let fallback_dup = outside_hunk();"),
            ),
            finding("F4", "src/target.rs", 1, Some("let unique = only_here();")),
        ];
        let report = ground_findings(&findings, &idx, |p| match p {
            "src/target.rs" => Some(
                "let fallback_dup = outside_hunk();\nok();\nlet fallback_dup = outside_hunk();\n"
                    .to_owned(),
            ),
            _ => None,
        });
        assert_eq!(report.relocated, 1);
        assert_eq!(report.ungrounded, 3);
        for i in 0..3 {
            assert_eq!(
                report.findings[i].status,
                GroundingStatus::Ungrounded {
                    reason: "ambiguous_relocation".to_owned(),
                },
                "finding index {i}"
            );
        }
        assert_eq!(
            report.findings[3].status,
            GroundingStatus::Relocated {
                original_path: "src/target.rs".to_owned(),
                original_line: 1,
                relocated_path: "src/caller.rs".to_owned(),
                relocated_line: 2,
            }
        );
    }
}
