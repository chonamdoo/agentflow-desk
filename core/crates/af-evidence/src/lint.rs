use std::collections::BTreeMap;

use af_core::lint::{DIFF_CHECK_RULES, FINDINGS_SHOWN_MAX};
use af_core::paths;
use af_core::secret::{SECRET_MARKER, secret_shaped, secret_shaped_path};
use serde_json::{Value as J, json};

use crate::glob;

pub type FileLines<'a> = dyn FnMut(&[u8]) -> Result<Option<u64>, String> + 'a;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedLine {
    pub no: u32,
    pub text: Vec<u8>,
    pub unterminated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileAdds {
    pub path: Vec<u8>,
    pub lines: Vec<AddedLine>,
}

struct Hunk {
    old: u64,
    new_start: u32,
    new: u64,
}

fn count(field: &[u8]) -> Option<(u64, Option<u64>)> {
    let text = std::str::from_utf8(field).ok()?;
    let (first, second) = match text.split_once(',') {
        Some((a, b)) => (a, Some(b)),
        None => (text, None),
    };
    Some((
        first.parse().ok()?,
        second.map(str::parse).transpose().ok()?,
    ))
}

fn hunk_header(line: &[u8]) -> Option<Hunk> {
    let rest = line.strip_prefix(b"@@ -")?;
    let mut parts = rest.split(|b| *b == b' ');
    let old = parts.next()?;
    let new = parts.next()?.strip_prefix(b"+")?;
    let (_, old_len) = count(old)?;
    let (new_start, new_len) = count(new)?;
    Some(Hunk {
        old: old_len.unwrap_or(1),
        new_start: u32::try_from(new_start).ok()?,
        new: new_len.unwrap_or(1),
    })
}

fn unquote(quoted: &[u8]) -> Option<Vec<u8>> {
    let inner = quoted.strip_prefix(b"\"")?.strip_suffix(b"\"")?;
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.iter().copied();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let escaped = bytes.next()?;
        out.push(match escaped {
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 11,
            b'\\' | b'"' => escaped,
            b'0'..=b'3' => {
                let d2 = bytes.next()?;
                let d3 = bytes.next()?;
                let digit = |d: u8| d.checked_sub(b'0').filter(|v| *v < 8);
                (digit(escaped)? << 6) | (digit(d2)? << 3) | digit(d3)?
            }
            _ => return None,
        });
    }
    Some(out)
}

fn new_side_path(rest: &[u8]) -> Option<Vec<u8>> {
    if rest == b"/dev/null" {
        return None;
    }
    let raw = if rest.first() == Some(&b'"') {
        unquote(rest)?
    } else {
        rest.strip_suffix(b"\t").unwrap_or(rest).to_vec()
    };
    Some(match raw.strip_prefix(b"b/") {
        Some(path) => path.to_vec(),
        None => raw,
    })
}

fn is_gitlink_header(line: &[u8]) -> bool {
    line.starts_with(b"new file mode 160000")
        || (line.starts_with(b"index ") && line.ends_with(b" 160000"))
}

pub fn parse_added(diff: &[u8]) -> Vec<FileAdds> {
    let mut files: Vec<FileAdds> = Vec::new();
    let mut current: Option<FileAdds> = None;
    let mut gitlink = false;
    let mut rows = diff.split(|b| *b == b'\n').peekable();
    while let Some(row) = rows.next() {
        if row.starts_with(b"diff --git ") {
            files.extend(current.take());
            gitlink = false;
        } else if is_gitlink_header(row) {
            gitlink = true;
        } else if let Some(rest) = row.strip_prefix(b"+++ ") {
            files.extend(current.take());
            current = new_side_path(rest).map(|path| FileAdds {
                path,
                lines: Vec::new(),
            });
        } else if let Some(hunk) = hunk_header(row) {
            consume_hunk(&mut rows, hunk, current.as_mut().filter(|_| !gitlink));
        }
    }
    files.extend(current);
    files.retain(|f| !f.lines.is_empty());
    files
}

fn consume_hunk<'a>(
    rows: &mut std::iter::Peekable<impl Iterator<Item = &'a [u8]>>,
    hunk: Hunk,
    mut file: Option<&mut FileAdds>,
) {
    let (mut old, mut new, mut no) = (hunk.old, hunk.new, hunk.new_start);
    let mut after_added = false;
    while let Some(row) = rows.peek().copied() {
        match row.first() {
            Some(b'-') if old > 0 => {
                old -= 1;
                after_added = false;
            }
            Some(b'+') if new > 0 => {
                new -= 1;
                after_added = true;
                if let Some(f) = file.as_deref_mut() {
                    f.lines.push(AddedLine {
                        no,
                        text: row[1..].to_vec(),
                        unterminated: false,
                    });
                }
                no = no.saturating_add(1);
            }
            Some(b'\\') => {
                if after_added
                    && let Some(last) = file.as_deref_mut().and_then(|f| f.lines.last_mut())
                {
                    last.unterminated = true;
                }
            }
            _ => break,
        }
        rows.next();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    DiffCheck,
    SizeLimits,
    SecretScan,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Kind> {
        match name {
            "diff-check" => Some(Kind::DiffCheck),
            "size-limits" => Some(Kind::SizeLimits),
            "secret-scan" => Some(Kind::SecretScan),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::DiffCheck => "diff-check",
            Kind::SizeLimits => "size-limits",
            Kind::SecretScan => "secret-scan",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub per_file: Option<u64>,
    pub total: Option<u64>,
    pub file_lines: Option<u64>,
    pub line_length: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub exclude: Vec<String>,
    pub rules: Vec<&'static str>,
    pub limits: Limits,
}

impl Spec {
    pub fn from_json(kind: &str, params: &J) -> Option<Spec> {
        let kind = Kind::parse(kind)?;
        let exclude = params["exclude"]
            .as_array()?
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let rules = match kind {
            Kind::DiffCheck => params["rules"]
                .as_array()?
                .iter()
                .map(|v| {
                    DIFF_CHECK_RULES
                        .into_iter()
                        .find(|r| Some(*r) == v.as_str())
                })
                .collect::<Option<Vec<_>>>()?,
            _ => Vec::new(),
        };
        let limit = |key: &str| params.get(key).and_then(J::as_u64);
        Some(Spec {
            kind,
            exclude,
            rules,
            limits: Limits {
                per_file: limit("max_added_lines_per_file"),
                total: limit("max_added_lines_total"),
                file_lines: limit("max_file_lines"),
                line_length: limit("max_line_length"),
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: Option<String>,
    pub line: Option<u32>,
    pub rule: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub total: usize,
    pub counts: BTreeMap<&'static str, usize>,
}

impl Report {
    fn push(&mut self, finding: Finding) {
        self.total += 1;
        *self.counts.entry(finding.rule).or_insert(0) += 1;
        if self.findings.len() < FINDINGS_SHOWN_MAX {
            self.findings.push(finding);
        }
    }

    pub fn truncated(&self) -> bool {
        self.total > self.findings.len()
    }

    pub fn clean(&self) -> bool {
        self.total == 0
    }

    pub fn to_json(&self) -> J {
        json!({
            "findings": self.findings.iter().map(|f| json!({
                "path": f.path, "line": f.line, "rule": f.rule,
            })).collect::<Vec<_>>(),
            "findings_count": self.total,
            "findings_truncated": self.truncated(),
            "counts": self.counts,
        })
    }

    pub fn text(&self, kind: Kind) -> String {
        let mut out = format!("{}: {} finding(s)\n", kind.name(), self.total);
        for f in &self.findings {
            let place = match (&f.path, f.line) {
                (Some(p), Some(l)) => format!("{p}:{l}"),
                (Some(p), None) => p.clone(),
                _ => "(total)".to_owned(),
            };
            out.push_str(&format!("{place}: {}\n", f.rule));
        }
        if self.truncated() {
            out.push_str(&format!(
                "… {} more not shown\n",
                self.total - self.findings.len()
            ));
        }
        out
    }
}

pub fn display_path(raw: &[u8]) -> String {
    let encoded = paths::encode(raw);
    if secret_shaped_path(&encoded) {
        SECRET_MARKER.to_owned()
    } else {
        encoded
    }
}

fn under_root(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    root.is_empty()
        || root == "."
        || path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub fn in_scope<'a>(spec: &Spec, files: &'a [FileAdds], root: &str) -> Vec<&'a FileAdds> {
    files
        .iter()
        .filter(|f| {
            let encoded = paths::encode(&f.path);
            under_root(&encoded, root) && !glob::any(&spec.exclude, &encoded)
        })
        .collect()
}

fn strip_cr(text: &[u8]) -> &[u8] {
    text.strip_suffix(b"\r").unwrap_or(text)
}

fn trailing_whitespace(text: &[u8]) -> bool {
    matches!(strip_cr(text).last(), Some(b' ' | b'\t' | 0x0b | 0x0c))
}

fn space_before_tab(text: &[u8]) -> bool {
    let mut seen_space = false;
    for b in text {
        match b {
            b' ' => seen_space = true,
            b'\t' if seen_space => return true,
            b'\t' => {}
            _ => return false,
        }
    }
    false
}

fn conflict_marker(text: &[u8]) -> bool {
    let text = strip_cr(text);
    text == b"======="
        || [&b"<<<<<<< "[..], b">>>>>>> ", b"||||||| "]
            .iter()
            .any(|m| text.starts_with(m))
}

fn line_hits(rule: &str, line: &AddedLine) -> bool {
    match rule {
        "trailing_whitespace" => trailing_whitespace(&line.text),
        "space_before_tab" => space_before_tab(&line.text),
        "conflict_marker" => conflict_marker(&line.text),
        "missing_final_newline" => line.unterminated,
        "crlf" => line.text.last() == Some(&b'\r'),
        _ => false,
    }
}

fn diff_check(spec: &Spec, files: &[&FileAdds], report: &mut Report) {
    for file in files {
        let path = display_path(&file.path);
        for line in &file.lines {
            for rule in DIFF_CHECK_RULES {
                if spec.rules.contains(&rule) && line_hits(rule, line) {
                    report.push(Finding {
                        path: Some(path.clone()),
                        line: Some(line.no),
                        rule,
                    });
                }
            }
        }
    }
}

fn secret_scan(files: &[&FileAdds], report: &mut Report) {
    for file in files {
        let path = display_path(&file.path);
        for line in &file.lines {
            if let Some(rule) = secret_shaped(&String::from_utf8_lossy(&line.text)) {
                report.push(Finding {
                    path: Some(path.clone()),
                    line: Some(line.no),
                    rule,
                });
            }
        }
    }
}

fn exceeds(value: usize, limit: Option<u64>) -> bool {
    limit.is_some_and(|max| u64::try_from(value).map_or(true, |v| v > max))
}

fn size_limits(
    limits: &Limits,
    files: &[&FileAdds],
    file_lines: &mut FileLines<'_>,
    report: &mut Report,
) -> Result<(), String> {
    let mut total = 0usize;
    for file in files {
        let path = display_path(&file.path);
        total += file.lines.len();
        if exceeds(file.lines.len(), limits.per_file) {
            report.push(Finding {
                path: Some(path.clone()),
                line: None,
                rule: "added_lines_per_file",
            });
        }
        if let (Some(max), Some(lines)) = (limits.file_lines, file_lines(&file.path)?)
            && lines > max
        {
            report.push(Finding {
                path: Some(path.clone()),
                line: None,
                rule: "file_lines",
            });
        }
        for line in &file.lines {
            let visible = String::from_utf8_lossy(strip_cr(&line.text))
                .chars()
                .count();
            if exceeds(visible, limits.line_length) {
                report.push(Finding {
                    path: Some(path.clone()),
                    line: Some(line.no),
                    rule: "line_length",
                });
            }
        }
    }
    if exceeds(total, limits.total) {
        report.push(Finding {
            path: None,
            line: None,
            rule: "added_lines_total",
        });
    }
    Ok(())
}

pub fn run(
    spec: &Spec,
    files: &[FileAdds],
    root: &str,
    file_lines: &mut FileLines<'_>,
) -> Result<Report, String> {
    let scoped = in_scope(spec, files, root);
    let mut report = Report::default();
    match spec.kind {
        Kind::DiffCheck => diff_check(spec, &scoped, &mut report),
        Kind::SecretScan => secret_scan(&scoped, &mut report),
        Kind::SizeLimits => size_limits(&spec.limits, &scoped, file_lines, &mut report)?,
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(kind: &str, params: J) -> Spec {
        Spec::from_json(kind, &params).expect("valid params")
    }

    fn all_rules() -> J {
        json!({"exclude": [], "rules": DIFF_CHECK_RULES})
    }

    fn no_files(_: &[u8]) -> Result<Option<u64>, String> {
        Ok(None)
    }

    fn diff_of(path: &str, hunks: &str) -> Vec<u8> {
        format!("diff --git a/{path} b/{path}\nindex 111..222 100644\n--- a/{path}\n+++ b/{path}\n{hunks}")
            .into_bytes()
    }

    #[test]
    fn added_lines_carry_new_side_numbers_across_hunks_and_ignore_deletions() {
        let diff = diff_of(
            "a.txt",
            "@@ -3,2 +3,0 @@\n-gone\n-gone2\n@@ -9,0 +8,2 @@\n+one\n+two\n@@ -20 +21 @@\n-old\n+new\n",
        );
        let files = parse_added(&diff);
        assert_eq!(files.len(), 1);
        let nos: Vec<u32> = files[0].lines.iter().map(|l| l.no).collect();
        assert_eq!(nos, vec![8, 9, 21]);
        assert_eq!(files[0].lines[2].text, b"new");
    }

    #[test]
    fn a_content_line_that_looks_like_a_header_is_content_not_a_file_boundary() {
        let diff = diff_of(
            "a.txt",
            "@@ -0,0 +1,3 @@\n++++ b/evil.txt\n+diff --git a/x b/x\n+@@ -1 +1 @@\n",
        );
        let files = parse_added(&diff);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, b"a.txt");
        assert_eq!(files[0].lines.len(), 3);
    }

    #[test]
    fn no_newline_marker_after_an_added_line_marks_it_unterminated_but_not_after_a_deleted_one() {
        let diff = diff_of(
            "a.txt",
            "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n",
        );
        let files = parse_added(&diff);
        assert!(files[0].lines[0].unterminated);
        let diff = diff_of(
            "b.txt",
            "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n",
        );
        assert!(!parse_added(&diff)[0].lines[0].unterminated);
    }

    #[test]
    fn quoted_and_tab_suffixed_paths_decode_to_raw_bytes_and_deleted_or_gitlink_files_add_nothing()
    {
        let mut diff = Vec::new();
        diff.extend(b"diff --git \"a/t\\303\\274\\\"q\" \"b/t\\303\\274\\\"q\"\n+++ \"b/t\\303\\274\\\"q\"\n@@ -0,0 +1 @@\n+x\n");
        diff.extend(b"diff --git a/my file b/my file\n+++ b/my file\t\n@@ -0,0 +1 @@\n+y\n");
        diff.extend(b"diff --git a/gone b/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-z\n");
        diff.extend(b"diff --git a/sub b/sub\nnew file mode 160000\nindex 0000000..abc 160000\n+++ b/sub\n@@ -0,0 +1 @@\n+Subproject commit abc\n");
        let files = parse_added(&diff);
        let paths: Vec<&[u8]> = files.iter().map(|f| f.path.as_slice()).collect();
        assert_eq!(paths, vec!["t\u{fc}\"q".as_bytes(), b"my file"]);
    }

    #[test]
    fn diff_check_flags_each_rule_on_added_lines_only_with_path_and_line() {
        let diff = diff_of(
            "a.txt",
            "@@ -0,0 +1,6 @@\n+ok\n+trail \n+ \tmix\n+<<<<<<< HEAD\n+crlf\r\n+=======\n\\ No newline at end of file\n",
        );
        let files = parse_added(&diff);
        let report = run(&spec("diff-check", all_rules()), &files, ".", &mut no_files).unwrap();
        let got: Vec<(u32, &str)> = report
            .findings
            .iter()
            .map(|f| (f.line.unwrap(), f.rule))
            .collect();
        assert_eq!(
            got,
            vec![
                (2, "trailing_whitespace"),
                (3, "space_before_tab"),
                (4, "conflict_marker"),
                (5, "crlf"),
                (6, "conflict_marker"),
                (6, "missing_final_newline"),
            ]
        );
        assert!(
            report
                .findings
                .iter()
                .all(|f| f.path.as_deref() == Some("a.txt"))
        );
    }

    #[test]
    fn diff_check_only_runs_the_declared_rules() {
        let diff = diff_of("a.txt", "@@ -0,0 +1,2 @@\n+trail \n+crlf\r\n");
        let files = parse_added(&diff);
        let only = json!({"exclude": [], "rules": ["crlf"]});
        let report = run(&spec("diff-check", only), &files, ".", &mut no_files).unwrap();
        assert_eq!(report.total, 1);
        assert_eq!(report.findings[0].rule, "crlf");
    }

    #[test]
    fn crlf_endings_are_not_trailing_whitespace_and_a_blank_added_line_is() {
        let diff = diff_of("a.txt", "@@ -0,0 +1,2 @@\n+text\r\n+   \n");
        let files = parse_added(&diff);
        let report = run(&spec("diff-check", all_rules()), &files, ".", &mut no_files).unwrap();
        let got: Vec<(u32, &str)> = report
            .findings
            .iter()
            .map(|f| (f.line.unwrap(), f.rule))
            .collect();
        assert_eq!(got, vec![(1, "crlf"), (2, "trailing_whitespace")]);
    }

    #[test]
    fn size_limits_check_every_declared_limit_and_never_an_undeclared_one() {
        let long = "x".repeat(11);
        let diff = diff_of("a.txt", &format!("@@ -0,0 +1,3 @@\n+a\n+{long}\n+c\n"));
        let files = parse_added(&diff);
        let limits = json!({"exclude": [], "max_added_lines_per_file": 2, "max_added_lines_total": 2,
                            "max_file_lines": 5, "max_line_length": 10});
        let mut lines = |_: &[u8]| Ok(Some(6));
        let report = run(&spec("size-limits", limits), &files, ".", &mut lines).unwrap();
        let rules: Vec<&str> = report.findings.iter().map(|f| f.rule).collect();
        assert_eq!(
            rules,
            vec![
                "added_lines_per_file",
                "file_lines",
                "line_length",
                "added_lines_total"
            ]
        );
        let none = json!({"exclude": []});
        let report = run(
            &spec("size-limits", none),
            &files,
            ".",
            &mut |_: &[u8]| Ok(Some(99)),
        )
        .unwrap();
        assert!(report.clean());
    }

    #[test]
    fn size_limits_surface_an_unreadable_file_as_an_error_not_a_pass() {
        let diff = diff_of("a.txt", "@@ -0,0 +1 @@\n+a\n");
        let files = parse_added(&diff);
        let limits = json!({"exclude": [], "max_file_lines": 1});
        let err = run(
            &spec("size-limits", limits),
            &files,
            ".",
            &mut |_: &[u8]| Err("unreadable".to_owned()),
        );
        assert_eq!(err, Err("unreadable".to_owned()));
    }

    #[test]
    fn secret_scan_reports_path_line_and_rule_but_never_the_matched_text() {
        let token = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
        let diff = diff_of(
            "conf.env",
            &format!("@@ -0,0 +1,2 @@\n+fine\n+token = {token}\n"),
        );
        let files = parse_added(&diff);
        let report = run(
            &spec("secret-scan", json!({"exclude": []})),
            &files,
            ".",
            &mut no_files,
        )
        .unwrap();
        assert_eq!(report.total, 1);
        assert_eq!(report.findings[0].line, Some(2));
        let rendered = format!("{}{}", report.to_json(), report.text(Kind::SecretScan));
        assert!(!rendered.contains(&token[..8]), "{rendered}");
        assert!(!rendered.contains("A1b2C3"), "{rendered}");
    }

    #[test]
    fn a_secret_shaped_path_is_withheld_from_findings() {
        let diff = diff_of(
            "API_TOKEN=abcdef1234567890/x.txt",
            "@@ -0,0 +1 @@\n+trail \n",
        );
        let files = parse_added(&diff);
        let report = run(&spec("diff-check", all_rules()), &files, ".", &mut no_files).unwrap();
        assert_eq!(report.findings[0].path.as_deref(), Some(SECRET_MARKER));
    }

    #[test]
    fn scope_limits_findings_to_the_stack_root_and_drops_excluded_globs() {
        let mut diff = diff_of("svc/a.txt", "@@ -0,0 +1 @@\n+t \n");
        diff.extend(diff_of("other/b.txt", "@@ -0,0 +1 @@\n+t \n"));
        diff.extend(diff_of("svc/gen/c.txt", "@@ -0,0 +1 @@\n+t \n"));
        let files = parse_added(&diff);
        let params = json!({"exclude": ["svc/gen/**"], "rules": ["trailing_whitespace"]});
        let report = run(&spec("diff-check", params), &files, "svc", &mut no_files).unwrap();
        let paths: Vec<_> = report
            .findings
            .iter()
            .filter_map(|f| f.path.as_deref())
            .collect();
        assert_eq!(paths, vec!["svc/a.txt"]);
    }

    #[test]
    fn findings_are_capped_but_the_total_and_counts_stay_exact_and_the_run_is_deterministic() {
        let body: String = (0..300).map(|_| "+t \n").collect();
        let diff = diff_of("a.txt", &format!("@@ -0,0 +1,300 @@\n{body}"));
        let files = parse_added(&diff);
        let params = json!({"exclude": [], "rules": ["trailing_whitespace"]});
        let first = run(
            &spec("diff-check", params.clone()),
            &files,
            ".",
            &mut no_files,
        )
        .unwrap();
        let second = run(&spec("diff-check", params), &files, ".", &mut no_files).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.total, 300);
        assert_eq!(first.findings.len(), FINDINGS_SHOWN_MAX);
        assert!(first.truncated());
        assert_eq!(first.counts["trailing_whitespace"], 300);
    }

    #[test]
    fn spec_from_json_rejects_unknown_rules_and_kinds() {
        assert!(
            Spec::from_json("diff-check", &json!({"exclude": [], "rules": ["nope"]})).is_none()
        );
        assert!(Spec::from_json("other", &json!({"exclude": []})).is_none());
        assert!(Spec::from_json("secret-scan", &json!({})).is_none());
    }
}
