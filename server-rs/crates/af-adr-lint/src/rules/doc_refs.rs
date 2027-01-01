use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path};
use std::process::Command;
use std::sync::RwLock;

use crate::Violation;
use crate::core_workspace::is_core_path;
use crate::diff::{FileDiff, FileStatus};
use crate::text::parallel_flat_map;

pub const DOC_REFS_RULE: &str = "doc-ref-shrink-only";
pub const DOC_REFS_LIST: &str = "tools/doc-ref-pending.txt";
pub const DOC_REFS_RULE_SOURCE: &str = "server-rs/crates/af-adr-lint/src/rules/doc_refs.rs";
pub const CORE_REPO_PREFIX: &str = "agentflow-core";
pub const EXTERNAL_REPO_PREFIX: &str = "external";
pub const REFERENCE_EXTENSIONS: [&str; 9] = [
    "rs", "ts", "tsx", "mjs", "sh", "toml", "json", "swift", "kt",
];

const CONVENTION: &str = "write a repo-root path (or a unique path suffix), or mark another repository with `agentflow-core:` / `agentflow-core@<sha>:` / `external:` (ADR-0029 §3.2)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocReference {
    pub prefix: Option<String>,
    pub path: String,
    pub ranges: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocRefFinding {
    pub doc: String,
    pub line: usize,
    pub span: String,
    pub reason: String,
}

impl DocRefFinding {
    pub fn key(&self) -> String {
        pending_key(&self.doc, &self.span)
    }
}

pub fn pending_key(doc: &str, span: &str) -> String {
    format!("{doc} {span}")
}

fn is_path_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b'-')
}

fn is_prefix_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'@' | b'-')
}

fn parse_line_number(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_ranges(text: &str) -> Option<Vec<(usize, usize)>> {
    let mut ranges = Vec::new();
    for part in text.split(',') {
        let part = part.trim();
        let range = match part.split_once('-') {
            Some((start, end)) => (parse_line_number(start)?, parse_line_number(end)?),
            None => {
                let line = parse_line_number(part)?;
                (line, line)
            }
        };
        ranges.push(range);
    }
    Some(ranges)
}

fn has_reference_extension(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    match file_name.rsplit_once('.') {
        Some((stem, ext)) => !stem.is_empty() && REFERENCE_EXTENSIONS.contains(&ext),
        None => false,
    }
}

pub fn parse_doc_reference(span: &str) -> Option<DocReference> {
    let span = span.trim();
    let (head, lines) = span.rsplit_once(':')?;
    let ranges = parse_ranges(lines)?;
    let (prefix, path) = match head.split_once(':') {
        Some((prefix, path)) => {
            if prefix.is_empty() || !prefix.bytes().all(is_prefix_char) {
                return None;
            }
            (Some(prefix.to_string()), path)
        }
        None => (None, head),
    };
    if path.is_empty() || !path.bytes().all(is_path_char) || !has_reference_extension(path) {
        return None;
    }
    Some(DocReference {
        prefix,
        path: path.to_string(),
        ranges,
    })
}

pub fn is_external_prefix(prefix: &str) -> bool {
    if prefix == CORE_REPO_PREFIX || prefix == EXTERNAL_REPO_PREFIX {
        return true;
    }
    match prefix.split_once('@') {
        Some((repo, sha)) => {
            repo == CORE_REPO_PREFIX
                && (7..=40).contains(&sha.len())
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        None => false,
    }
}

pub fn code_spans(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let run_at = |start: usize| bytes[start..].iter().take_while(|&&b| b == b'`').count();
    let mut spans = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'`' {
            index += 1;
            continue;
        }
        let open = run_at(index);
        let content_start = index + open;
        let mut cursor = content_start;
        let mut close = None;
        while cursor < bytes.len() {
            if bytes[cursor] == b'`' {
                let run = run_at(cursor);
                if run == open {
                    close = Some(cursor);
                    break;
                }
                cursor += run;
            } else {
                cursor += 1;
            }
        }
        match close {
            Some(end) => {
                spans.push(&line[content_start..end]);
                index = end + open;
            }
            None => index = content_start,
        }
    }
    spans
}

fn fence_marker(line: &str) -> Option<(u8, usize)> {
    let trimmed = line.trim_start();
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let run = trimmed.bytes().take_while(|&b| b == first).count();
    (run >= 3).then_some((first, run))
}

pub fn is_scanned_doc(path: &str) -> bool {
    if is_core_path(path) {
        return false;
    }
    let in_doc_tree =
        (path.starts_with("docs/") || path.starts_with("design/")) && path.ends_with(".md");
    in_doc_tree || path == "AGENTS.md" || path.ends_with("/AGENTS.md")
}

fn resolve_in_tracked(
    tracked: &HashSet<&str>,
    by_name: &HashMap<&str, Vec<&str>>,
    doc: &str,
    path: &str,
) -> Result<String, String> {
    if path.starts_with("./") || path.starts_with("../") {
        let base = Path::new(doc).parent().unwrap_or(Path::new(""));
        let mut parts: Vec<String> = Vec::new();
        for component in base.join(path).components() {
            match component {
                Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    if parts.pop().is_none() {
                        return Err(format!("relative path `{path}` leaves this repository"));
                    }
                }
                _ => {}
            }
        }
        let joined = parts.join("/");
        return if tracked.contains(joined.as_str()) {
            Ok(joined)
        } else {
            Err(format!("no tracked file `{joined}`"))
        };
    }
    if tracked.contains(path) {
        return Ok(path.to_string());
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let suffix = format!("/{path}");
    let candidates: Vec<&&str> = by_name
        .get(name)
        .map(|paths| paths.iter().filter(|p| p.ends_with(&suffix)).collect())
        .unwrap_or_default();
    match candidates.as_slice() {
        [] => Err(format!("no tracked file matches `{path}`")),
        [single] => Ok((**single).to_string()),
        many => Err(format!(
            "`{path}` is ambiguous ({} tracked files match)",
            many.len()
        )),
    }
}

fn read_line_count(root: &Path, path: &str) -> Option<usize> {
    fs::read(root.join(path)).ok().map(|bytes| {
        let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
        newlines + usize::from(bytes.last().is_some_and(|&b| b != b'\n'))
    })
}

pub fn collect_doc_ref_findings(
    repo_root: &Path,
    tracked: &[String],
) -> BTreeMap<String, DocRefFinding> {
    let tracked_set: HashSet<&str> = tracked.iter().map(String::as_str).collect();
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for path in tracked.iter().filter(|path| !is_core_path(path)) {
        let name = path.rsplit('/').next().unwrap_or(path.as_str());
        by_name.entry(name).or_default().push(path.as_str());
    }
    let docs: Vec<&String> = tracked.iter().filter(|path| is_scanned_doc(path)).collect();
    let line_counts: RwLock<HashMap<String, Option<usize>>> = RwLock::new(HashMap::new());
    let get_line_count = |target: &str| -> Option<usize> {
        if let Ok(cache) = line_counts.read()
            && let Some(cached) = cache.get(target)
        {
            return *cached;
        }
        let count = read_line_count(repo_root, target);
        if let Ok(mut cache) = line_counts.write() {
            cache.insert(target.to_string(), count);
        }
        count
    };
    let found_list = parallel_flat_map(&docs, 16, |doc, out: &mut Vec<DocRefFinding>| {
        let Ok(text) = fs::read_to_string(repo_root.join(doc)) else {
            return;
        };
        let mut seen = HashSet::new();
        let mut fence: Option<(u8, usize)> = None;
        for (line_index, line) in text.lines().enumerate() {
            if let Some((marker, run)) = fence_marker(line) {
                match fence {
                    None => {
                        fence = Some((marker, run));
                        continue;
                    }
                    Some((open, open_run)) if open == marker && run >= open_run => {
                        fence = None;
                        continue;
                    }
                    Some(_) => {}
                }
            }
            if fence.is_some() {
                continue;
            }
            for span in code_spans(line) {
                let Some(reference) = parse_doc_reference(span) else {
                    continue;
                };
                let check = if let Some(prefix) = &reference.prefix {
                    if is_external_prefix(prefix) {
                        Ok(())
                    } else {
                        Err(format!("unknown repository prefix `{prefix}:`"))
                    }
                } else {
                    resolve_in_tracked(&tracked_set, &by_name, doc, &reference.path).and_then(
                        |target| {
                            let Some(count) = get_line_count(&target) else {
                                return Err(format!("`{target}` could not be read"));
                            };
                            for &(start, end) in &reference.ranges {
                                if start == 0 || start > end {
                                    return Err(format!(
                                        "line range {start}-{end} is not a valid range"
                                    ));
                                }
                                if end > count {
                                    return Err(format!(
                                        "line {end} is past the end of `{target}` ({count} lines)"
                                    ));
                                }
                            }
                            Ok(())
                        },
                    )
                };
                if let Err(reason) = check {
                    let trimmed_span = span.trim().to_string();
                    if seen.insert(trimmed_span.clone()) {
                        out.push(DocRefFinding {
                            doc: (*doc).clone(),
                            line: line_index + 1,
                            span: trimmed_span,
                            reason,
                        });
                    }
                }
            }
        }
    });
    let mut findings = BTreeMap::new();
    for finding in found_list {
        findings.entry(finding.key()).or_insert(finding);
    }
    findings
}

pub fn render_doc_ref_pending(findings: &BTreeMap<String, DocRefFinding>) -> String {
    findings.keys().map(|key| format!("{key}\n")).collect()
}

fn list_violation(line: usize, message: String) -> Violation {
    Violation {
        rule: DOC_REFS_RULE,
        path: DOC_REFS_LIST.to_string(),
        line,
        message,
    }
}

pub fn check_doc_refs_state(
    findings: &BTreeMap<String, DocRefFinding>,
    list: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(list_violation(
            1,
            "the doc reference pending list is missing; it may not be deleted, only emptied line by line as references are fixed (ADR-0029 §3.2)".to_string(),
        ));
        return;
    };
    let mut listed = BTreeSet::new();
    for (index, raw) in list.lines().enumerate() {
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if !entry.contains(' ') {
            violations.push(list_violation(
                index + 1,
                format!("malformed entry `{entry}`; expected `<doc path> <reference>`"),
            ));
            continue;
        }
        if !listed.insert(entry.to_string()) {
            violations.push(list_violation(
                index + 1,
                format!("duplicate entry `{entry}`"),
            ));
            continue;
        }
        if !findings.contains_key(entry) {
            violations.push(list_violation(
                index + 1,
                format!(
                    "entry `{entry}` is no longer a broken reference; remove this line so the list shrinks (ADR-0029 §3.2)"
                ),
            ));
        }
    }
    for (key, finding) in findings {
        if listed.contains(key) {
            continue;
        }
        violations.push(Violation {
            rule: DOC_REFS_RULE,
            path: finding.doc.clone(),
            line: finding.line,
            message: format!(
                "new broken reference `{}`: {}; {CONVENTION}. {DOC_REFS_LIST} may only shrink",
                finding.span, finding.reason
            ),
        });
    }
}

pub fn tracked_files(repo_root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["ls-files", "-z"])
        .output()
        .map_err(|err| format!("could not run git ls-files: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "git ls-files failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty() && repo_root.join(path).is_file())
        .map(str::to_string)
        .collect())
}

pub(crate) fn check_doc_refs_repo_with_tracked(
    repo_root: &Path,
    tracked: &[String],
    violations: &mut Vec<Violation>,
) {
    let list_path = repo_root.join(DOC_REFS_LIST);
    if !list_path.exists() && !repo_root.join(DOC_REFS_RULE_SOURCE).exists() {
        return;
    }
    let findings = collect_doc_ref_findings(repo_root, tracked);
    let list = fs::read_to_string(&list_path).ok();
    check_doc_refs_state(&findings, list.as_deref(), violations);
}

pub fn check_doc_refs_repo(repo_root: &Path, violations: &mut Vec<Violation>) {
    let list_path = repo_root.join(DOC_REFS_LIST);
    if !list_path.exists() && !repo_root.join(DOC_REFS_RULE_SOURCE).exists() {
        return;
    }
    let tracked = match tracked_files(repo_root) {
        Ok(tracked) => tracked,
        Err(message) => {
            violations.push(list_violation(1, message));
            return;
        }
    };
    check_doc_refs_repo_with_tracked(repo_root, &tracked, violations);
}

fn touches_pending_list(file_diff: &FileDiff) -> bool {
    [&file_diff.old_path, &file_diff.new_path]
        .into_iter()
        .any(|path| path.as_deref() == Some(DOC_REFS_LIST))
}

fn introduces_rule(file_diffs: &[FileDiff]) -> bool {
    file_diffs.iter().any(|file_diff| {
        file_diff.status == FileStatus::Added
            && file_diff.new_path.as_deref() == Some(DOC_REFS_RULE_SOURCE)
    })
}

pub fn check_doc_refs_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = introduces_rule(file_diffs);
    for file_diff in file_diffs.iter().filter(|diff| touches_pending_list(diff)) {
        if file_diff.is_binary {
            violations.push(list_violation(
                1,
                "the doc reference pending list changed as a binary diff; it must stay a reviewable text file that only shrinks (ADR-0029 §3.2)".to_string(),
            ));
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(list_violation(
                1,
                "the doc reference pending list may not be deleted; remove only the lines of references you fix (ADR-0029 §3.2)".to_string(),
            )),
            FileStatus::Renamed => violations.push(list_violation(
                1,
                "the doc reference pending list may not be renamed or replaced by a rename (ADR-0029 §3.2)".to_string(),
            )),
            FileStatus::Added if !bootstrap => violations.push(list_violation(
                1,
                format!(
                    "the doc reference pending list may be created only together with {DOC_REFS_RULE_SOURCE}; recreating it later would let it grow (ADR-0029 §3.2)"
                ),
            )),
            FileStatus::Added => {}
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(list_violation(
                        line,
                        format!(
                            "added line `{text}` grows the doc reference pending list; it may only shrink, so fix the reference instead (ADR-0029 §3.2)"
                        ),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DOC_REFS_LIST, DOC_REFS_RULE, DOC_REFS_RULE_SOURCE, code_spans, is_external_prefix,
        parse_doc_reference,
    };
    use crate::lint_diff_text;

    fn rule_hits(diff: &str) -> Vec<usize> {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == DOC_REFS_RULE)
            .map(|v| v.line)
            .collect()
    }

    fn modified_diff(body: &str) -> String {
        format!(
            "diff --git a/{DOC_REFS_LIST} b/{DOC_REFS_LIST}\nindex 1111111..2222222 100644\n--- a/{DOC_REFS_LIST}\n+++ b/{DOC_REFS_LIST}\n{body}"
        )
    }

    fn created_diff(path: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,1 @@\n+docs/a.md x.rs:1\n"
        )
    }

    #[test]
    fn parses_plain_ranged_and_listed_references() {
        let plain = parse_doc_reference("src/lib.rs:12").expect("plain");
        assert_eq!(plain.prefix, None);
        assert_eq!(plain.path, "src/lib.rs");
        assert_eq!(plain.ranges, vec![(12, 12)]);
        let listed = parse_doc_reference("pane.rs:39, 3135-3142").expect("listed");
        assert_eq!(listed.ranges, vec![(39, 39), (3135, 3142)]);
        let prefixed = parse_doc_reference("agentflow-core:crates/x.rs:5-6").expect("prefixed");
        assert_eq!(prefixed.prefix.as_deref(), Some("agentflow-core"));
        assert_eq!(prefixed.path, "crates/x.rs");
    }

    #[test]
    fn ignores_spans_that_are_not_whole_references() {
        for span in [
            "src/lib.rs",
            "lib.rs:",
            "lib.rs:abc",
            "notes.md:12",
            "cargo test lib.rs:12",
            ":149",
            "a.rs:1-",
        ] {
            assert!(parse_doc_reference(span).is_none(), "{span}");
        }
    }

    #[test]
    fn external_prefixes_follow_the_convention() {
        assert!(is_external_prefix("agentflow-core"));
        assert!(is_external_prefix("agentflow-core@5942482"));
        assert!(is_external_prefix("external"));
        assert!(!is_external_prefix("af"));
        assert!(!is_external_prefix("server"));
        assert!(!is_external_prefix("agentflow-core@XYZ1234"));
        assert!(!is_external_prefix("agentflow-core@abc"));
    }

    #[test]
    fn code_spans_match_equal_backtick_runs() {
        assert_eq!(
            code_spans("a `x.rs:1` b `y.rs:2`"),
            vec!["x.rs:1", "y.rs:2"]
        );
        assert_eq!(code_spans("``a ` b`` `c.rs:3`"), vec!["a ` b", "c.rs:3"]);
        assert!(code_spans("unclosed `x.rs:1").is_empty());
    }

    #[test]
    fn appending_or_replacing_a_pending_entry_is_a_violation() {
        let append = modified_diff("@@ -1,1 +1,2 @@\n docs/a.md x.rs:1\n+docs/a.md y.rs:2\n");
        assert_eq!(rule_hits(&append), vec![2]);
        let replace = modified_diff("@@ -1,1 +1,1 @@\n-docs/a.md x.rs:1\n+docs/a.md y.rs:2\n");
        assert_eq!(rule_hits(&replace), vec![1]);
    }

    #[test]
    fn removing_pending_entries_is_allowed() {
        let diff = modified_diff("@@ -1,2 +1,1 @@\n docs/a.md x.rs:1\n-docs/a.md y.rs:2\n");
        assert!(rule_hits(&diff).is_empty());
    }

    #[test]
    fn creating_the_list_needs_the_rule_source_in_the_same_diff() {
        assert_eq!(rule_hits(&created_diff(DOC_REFS_LIST)), vec![1]);
        let bootstrap = created_diff(DOC_REFS_RULE_SOURCE) + &created_diff(DOC_REFS_LIST);
        assert!(rule_hits(&bootstrap).is_empty());
    }

    #[test]
    fn deleting_renaming_or_binary_replacing_the_list_is_a_violation() {
        let deleted = format!(
            "diff --git a/{DOC_REFS_LIST} b/{DOC_REFS_LIST}\ndeleted file mode 100644\n--- a/{DOC_REFS_LIST}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-docs/a.md x.rs:1\n"
        );
        assert_eq!(rule_hits(&deleted), vec![1]);
        let renamed = format!(
            "diff --git a/{DOC_REFS_LIST} b/other.txt\nsimilarity index 100%\nrename from {DOC_REFS_LIST}\nrename to other.txt\n"
        );
        assert_eq!(rule_hits(&renamed), vec![1]);
        let binary = format!(
            "diff --git a/{DOC_REFS_LIST} b/{DOC_REFS_LIST}\nindex 1111111..2222222 100644\nBinary files a/{DOC_REFS_LIST} and b/{DOC_REFS_LIST} differ\n"
        );
        assert_eq!(rule_hits(&binary), vec![1]);
    }
}
