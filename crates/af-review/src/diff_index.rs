use std::collections::{BTreeMap, BTreeSet};

use af_core::ledger::sha256_hex;
use af_core::record::{ReviewCoverage, ReviewCoverageState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl FileStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FileStatus::Added => "added",
            FileStatus::Modified => "modified",
            FileStatus::Deleted => "deleted",
            FileStatus::Renamed => "renamed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HunkLine {
    Context {
        old_line: u64,
        new_line: u64,
        text: String,
    },
    Added {
        new_line: u64,
        text: String,
    },
    Deleted {
        old_line: u64,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: u64,
    pub old_count: u64,
    pub new_start: u64,
    pub new_count: u64,
    pub lines: Vec<HunkLine>,
}

impl DiffHunk {
    pub fn contains_new_line(&self, line: u64) -> bool {
        if self.new_count == 0 {
            return false;
        }
        line >= self.new_start && line < self.new_start.saturating_add(self.new_count)
    }

    pub fn contains_old_line(&self, line: u64) -> bool {
        if self.old_count == 0 {
            return false;
        }
        line >= self.old_start && line < self.old_start.saturating_add(self.old_count)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffFile {
    pub item_id: String,
    pub path: String,
    pub old_path: String,
    pub status: FileStatus,
    pub binary: bool,
    pub insertions: u64,
    pub deletions: u64,
    pub hunks: Vec<DiffHunk>,
    pub fingerprint: String,
    pub raw_patch: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcludedFile {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffIndex {
    pub reviewable: Vec<DiffFile>,
    pub excluded: Vec<ExcludedFile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverageStatus {
    Reviewed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverageEntry {
    pub status: CoverageStatus,
    pub path: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverageReport {
    pub total: u64,
    pub reviewed: u64,
    pub skipped: u64,
    pub unmentioned: u64,
    pub excluded: u64,
    pub unmentioned_paths: Vec<String>,
    pub terminal_state: ReviewCoverageState,
    pub require_full_coverage: bool,
}

impl CoverageReport {
    pub fn blocks_approval(&self) -> bool {
        self.require_full_coverage
            && (self.unmentioned > 0 || (self.total > 0 && self.reviewed == 0))
    }

    pub fn to_record(&self) -> ReviewCoverage {
        ReviewCoverage {
            total: self.total,
            reviewed: self.reviewed,
            skipped: self.skipped,
            unmentioned: self.unmentioned,
            excluded: self.excluded,
            terminal_state: self.terminal_state,
            require_full_coverage: self.require_full_coverage,
        }
    }
}

fn is_always_reviewable(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.starts_with(".agent-flow/")
        || lower.starts_with(".github/workflows/")
        || lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
        || lower.ends_with(".test.ts")
        || lower.ends_with(".test.tsx")
        || lower.ends_with(".test.js")
        || lower.ends_with(".spec.ts")
        || lower.ends_with(".spec.tsx")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_test.go")
        || lower.ends_with("_test.py")
        || lower
            .rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("test_") && name.ends_with(".py"))
}

fn exclusion_reason(path: &str, binary: bool, extra_excludes: &[String]) -> Option<String> {
    if binary {
        return Some("binary".to_owned());
    }
    if is_always_reviewable(path) {
        return None;
    }
    let lower = path.to_ascii_lowercase();
    let basename = lower.rsplit('/').next().unwrap_or(&lower);
    if matches!(
        basename,
        "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "cargo.lock"
            | "poetry.lock"
            | "uv.lock"
            | "gemfile.lock"
            | "composer.lock"
            | "go.sum"
    ) {
        return Some("lockfile".to_owned());
    }
    if basename.ends_with(".min.js")
        || basename.ends_with(".min.css")
        || basename.ends_with(".map")
        || basename.ends_with(".snap")
    {
        return Some("generated".to_owned());
    }
    for pat in extra_excludes {
        if simple_glob_match(pat, path) {
            return Some(format!("exclude:{pat}"));
        }
    }
    None
}

fn simple_glob_match(pattern: &str, path: &str) -> bool {
    let p_segs: Vec<&str> = pattern
        .trim_start_matches("./")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let s_segs: Vec<&str> = path
        .trim_start_matches("./")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match_segs(&p_segs, &s_segs)
}

fn match_segs(pat: &[&str], path: &[&str]) -> bool {
    match (pat.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segs(&pat[1..], path) || (!path.is_empty() && match_segs(pat, &path[1..]))
        }
        (Some(p), Some(s)) => {
            match_seg(
                p.to_ascii_lowercase().as_bytes(),
                s.to_ascii_lowercase().as_bytes(),
            ) && match_segs(&pat[1..], &path[1..])
        }
        _ => false,
    }
}

fn match_seg(pat: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_i) = (None, 0usize);
    while ti < text.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            match_i = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            match_i += 1;
            ti = match_i;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

fn parse_hunk_header(line: &str) -> Option<(u64, u64, u64, u64)> {
    let rest = line.strip_prefix("@@ -")?;
    let (range_part, _) = rest.split_once(" @@")?;
    let (old_part, new_part) = range_part.split_once(" +")?;
    let parse_pair = |s: &str| -> Option<(u64, u64)> {
        if let Some((a, b)) = s.split_once(',') {
            Some((a.parse().ok()?, b.parse().ok()?))
        } else {
            Some((s.parse().ok()?, 1))
        }
    };
    let (old_start, old_count) = parse_pair(old_part)?;
    let (new_start, new_count) = parse_pair(new_part)?;
    Some((old_start, old_count, new_start, new_count))
}

fn parse_diff_git_header(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("diff --git a/")?;
    let (old_path, new_path) = rest.split_once(" b/")?;
    Some((old_path.to_owned(), new_path.to_owned()))
}

fn normalize_rel_path(path: &str) -> String {
    path.trim()
        .trim_matches('`')
        .trim_start_matches("./")
        .replace('\\', "/")
}

fn build_diff_file(block: &str) -> Option<DiffFile> {
    let mut lines = block.lines();
    let header = lines.next()?;
    let (mut old_path, mut new_path) = parse_diff_git_header(header)?;
    let mut status = FileStatus::Modified;
    let mut binary = false;
    let mut insertions = 0u64;
    let mut deletions = 0u64;
    let mut hunks: Vec<DiffHunk> = Vec::new();
    let mut current: Option<(DiffHunk, u64, u64)> = None;

    for line in lines {
        if let Some(rest) = line.strip_prefix("rename from ") {
            old_path = rest.to_owned();
            status = FileStatus::Renamed;
        } else if let Some(rest) = line.strip_prefix("rename to ") {
            new_path = rest.to_owned();
            status = FileStatus::Renamed;
        } else if line.starts_with("new file mode ") {
            status = FileStatus::Added;
        } else if line.starts_with("deleted file mode ") {
            status = FileStatus::Deleted;
        } else if line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
        {
            binary = true;
        } else if let Some(p) = line.strip_prefix("--- ") {
            if p == "/dev/null" {
                status = FileStatus::Added;
            } else if let Some(stripped) = p.strip_prefix("a/") {
                old_path = stripped.to_owned();
            }
        } else if let Some(p) = line.strip_prefix("+++ ") {
            if p == "/dev/null" {
                status = FileStatus::Deleted;
            } else if let Some(stripped) = p.strip_prefix("b/") {
                new_path = stripped.to_owned();
            }
        } else if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
            if let Some((hunk, _, _)) = current.take() {
                hunks.push(hunk);
            }
            current = Some((
                DiffHunk {
                    old_start,
                    old_count,
                    new_start,
                    new_count,
                    lines: Vec::new(),
                },
                old_start,
                new_start,
            ));
        } else if let Some((hunk, old_ln, new_ln)) = current.as_mut() {
            if let Some(text) = line.strip_prefix('+') {
                insertions += 1;
                hunk.lines.push(HunkLine::Added {
                    new_line: *new_ln,
                    text: text.to_owned(),
                });
                *new_ln += 1;
            } else if let Some(text) = line.strip_prefix('-') {
                deletions += 1;
                hunk.lines.push(HunkLine::Deleted {
                    old_line: *old_ln,
                    text: text.to_owned(),
                });
                *old_ln += 1;
            } else if let Some(text) = line.strip_prefix(' ') {
                hunk.lines.push(HunkLine::Context {
                    old_line: *old_ln,
                    new_line: *new_ln,
                    text: text.to_owned(),
                });
                *old_ln += 1;
                *new_ln += 1;
            }
        }
    }
    if let Some((hunk, _, _)) = current.take() {
        hunks.push(hunk);
    }

    let path = if status == FileStatus::Deleted {
        old_path.clone()
    } else {
        new_path
    };
    let id_input = format!("{old_path}\0{path}");
    let item_id = format!("review:{}", &sha256_hex(id_input.as_bytes())[..16]);
    let fingerprint = sha256_hex(block.as_bytes());
    Some(DiffFile {
        item_id,
        path,
        old_path,
        status,
        binary,
        insertions,
        deletions,
        hunks,
        fingerprint,
        raw_patch: block.to_owned(),
    })
}

impl DiffIndex {
    pub fn parse(diff: &str, extra_excludes: &[String]) -> Self {
        let mut blocks: Vec<&str> = Vec::new();
        let mut start: Option<usize> = None;
        let mut offset = 0usize;
        for raw_line in diff.split_inclusive('\n') {
            if raw_line.starts_with("diff --git ") {
                if let Some(s) = start {
                    blocks.push(&diff[s..offset]);
                }
                start = Some(offset);
            }
            offset += raw_line.len();
        }
        if let Some(s) = start {
            blocks.push(&diff[s..]);
        }

        let mut reviewable = Vec::new();
        let mut excluded = Vec::new();
        for block in blocks {
            let Some(file) = build_diff_file(block) else {
                continue;
            };
            if let Some(reason) = exclusion_reason(&file.path, file.binary, extra_excludes) {
                excluded.push(ExcludedFile {
                    path: file.path,
                    reason,
                });
            } else {
                reviewable.push(file);
            }
        }
        DiffIndex {
            reviewable,
            excluded,
        }
    }

    pub fn reviewable_paths(&self) -> Vec<String> {
        self.reviewable.iter().map(|f| f.path.clone()).collect()
    }

    pub fn find(&self, path: &str) -> Option<&DiffFile> {
        let norm = normalize_rel_path(path);
        self.reviewable
            .iter()
            .find(|f| f.path == norm || f.old_path == norm)
    }

    pub fn deleted_files(&self) -> Vec<&DiffFile> {
        self.reviewable
            .iter()
            .filter(|f| f.status == FileStatus::Deleted)
            .collect()
    }

    pub fn render_deleted_context(&self) -> Option<String> {
        let deleted = self.deleted_files();
        if deleted.is_empty() {
            return None;
        }
        let mut out = String::from("\n## Deleted Files (Interface-Removal Context)\n");
        out.push_str("Check callers in the detached checkout for every removed file/interface below; distinguish unintended regressions (must-fix) from intentional breaking changes.\n");
        let mut total_preview = 0usize;
        for f in deleted {
            out.push_str(&format!(
                "- `{}` (deleted, -{} lines)\n",
                f.path, f.deletions
            ));
            let mut per_file = 0usize;
            for hunk in &f.hunks {
                for line in &hunk.lines {
                    if total_preview >= 24 || per_file >= 6 {
                        break;
                    }
                    if let HunkLine::Deleted { text, .. } = line {
                        let trimmed = text.trim();
                        let looks_like_decl = [
                            "pub ",
                            "export ",
                            "fn ",
                            "struct ",
                            "enum ",
                            "trait ",
                            "class ",
                            "interface ",
                            "type ",
                            "def ",
                            "func ",
                            "fun ",
                            "const ",
                        ]
                        .iter()
                        .any(|prefix| trimmed.starts_with(prefix));
                        if looks_like_decl {
                            let clipped: String = trimmed.chars().take(120).collect();
                            out.push_str(&format!("  - removed: `{clipped}`\n"));
                            per_file += 1;
                            total_preview += 1;
                        }
                    }
                }
            }
        }
        Some(out)
    }

    pub fn render_inventory(&self) -> Option<String> {
        if self.reviewable.is_empty() && self.excluded.is_empty() {
            return None;
        }
        let mut out = String::from("\n## Diff Inventory\n");
        out.push_str(&format!(
            "- reviewable_files: {} | excluded_files: {}\n",
            self.reviewable.len(),
            self.excluded.len()
        ));
        for f in &self.reviewable {
            out.push_str(&format!(
                "- [{}] `{}` ({}, +{} / -{}, {} hunk(s))\n",
                f.item_id,
                f.path,
                f.status.as_str(),
                f.insertions,
                f.deletions,
                f.hunks.len()
            ));
        }
        if !self.excluded.is_empty() {
            out.push_str("\nExcluded (non-reviewable):\n");
            for ex in &self.excluded {
                out.push_str(&format!("- `{}` ({})\n", ex.path, ex.reason));
            }
        }
        out.push_str(
            "\nAccount for every reviewable file with one line per file (`coverage: reviewed <path>` or `coverage: skipped <path> — <reason>`).\n",
        );
        Some(out)
    }

    pub fn evaluate_coverage(
        &self,
        entries: &[CoverageEntry],
        require_full_coverage: bool,
    ) -> CoverageReport {
        let reviewable_set: BTreeSet<&str> =
            self.reviewable.iter().map(|f| f.path.as_str()).collect();
        let mut by_path: BTreeMap<String, CoverageStatus> = BTreeMap::new();
        for entry in entries {
            let norm = normalize_rel_path(&entry.path);
            if reviewable_set.contains(norm.as_str()) {
                by_path.insert(norm, entry.status);
            }
        }
        let mut reviewed = 0u64;
        let mut skipped = 0u64;
        let mut unmentioned_paths = Vec::new();
        for file in &self.reviewable {
            match by_path.get(&file.path) {
                Some(CoverageStatus::Reviewed) => reviewed += 1,
                Some(CoverageStatus::Skipped) => skipped += 1,
                None => unmentioned_paths.push(file.path.clone()),
            }
        }
        let total = self.reviewable.len() as u64;
        let unmentioned = unmentioned_paths.len() as u64;
        let excluded = self.excluded.len() as u64;
        let terminal_state = if total == 0 || (unmentioned == 0 && skipped == 0) {
            ReviewCoverageState::Complete
        } else if reviewed == 0 {
            ReviewCoverageState::Failed
        } else {
            ReviewCoverageState::Partial
        };
        CoverageReport {
            total,
            reviewed,
            skipped,
            unmentioned,
            excluded,
            unmentioned_paths,
            terminal_state,
            require_full_coverage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_DIFF: &str = "\
diff --git a/crates/af-cli/src/review.rs b/crates/af-cli/src/review.rs
index 1111111..2222222 100644
--- a/crates/af-cli/src/review.rs
+++ b/crates/af-cli/src/review.rs
@@ -10,2 +10,3 @@ fn a() {
     let x = 1;
+    let y = 2;
     x
diff --git a/package-lock.json b/package-lock.json
index 1111111..2222222 100644
--- a/package-lock.json
+++ b/package-lock.json
@@ -1 +1 @@
-a
+b
diff --git a/.agent-flow/profiles/rust.local.yaml b/.agent-flow/profiles/rust.local.yaml
new file mode 100644
--- /dev/null
+++ b/.agent-flow/profiles/rust.local.yaml
@@ -0,0 +1 @@
+gates: []
diff --git a/tests/unit/package-lock.json b/tests/unit/package-lock.json
index 1111111..2222222 100644
--- a/tests/unit/package-lock.json
+++ b/tests/unit/package-lock.json
@@ -1 +1 @@
-1
+2
diff --git a/logo.png b/logo.png
Binary files a/logo.png and b/logo.png differ
";

    #[test]
    fn diff_index_excludes_locks_and_binaries_but_keeps_af_and_tests() {
        let idx = DiffIndex::parse(SAMPLE_DIFF, &[]);
        let rev_paths = idx.reviewable_paths();
        assert_eq!(
            rev_paths,
            vec![
                "crates/af-cli/src/review.rs",
                ".agent-flow/profiles/rust.local.yaml",
                "tests/unit/package-lock.json",
            ]
        );
        assert_eq!(idx.excluded.len(), 2);
        assert_eq!(idx.excluded[0].path, "package-lock.json");
        assert_eq!(idx.excluded[0].reason, "lockfile");
        assert_eq!(idx.excluded[1].path, "logo.png");
        assert_eq!(idx.excluded[1].reason, "binary");
        assert!(idx.reviewable[0].hunks[0].contains_new_line(11));
    }

    #[test]
    fn coverage_report_fails_closed_when_reviewable_file_omitted() {
        let idx = DiffIndex::parse(SAMPLE_DIFF, &[]);
        let partial = idx.evaluate_coverage(
            &[CoverageEntry {
                status: CoverageStatus::Reviewed,
                path: "crates/af-cli/src/review.rs".to_owned(),
                reason: None,
            }],
            true,
        );
        assert_eq!(partial.total, 3);
        assert_eq!(partial.reviewed, 1);
        assert_eq!(partial.unmentioned, 2);
        assert_eq!(partial.terminal_state, ReviewCoverageState::Partial);
        assert!(partial.blocks_approval());

        let complete = idx.evaluate_coverage(
            &[
                CoverageEntry {
                    status: CoverageStatus::Reviewed,
                    path: "crates/af-cli/src/review.rs".to_owned(),
                    reason: None,
                },
                CoverageEntry {
                    status: CoverageStatus::Reviewed,
                    path: ".agent-flow/profiles/rust.local.yaml".to_owned(),
                    reason: None,
                },
                CoverageEntry {
                    status: CoverageStatus::Reviewed,
                    path: "tests/unit/package-lock.json".to_owned(),
                    reason: None,
                },
            ],
            true,
        );
        assert_eq!(complete.terminal_state, ReviewCoverageState::Complete);
        assert!(!complete.blocks_approval());
    }

    #[test]
    fn deleted_files_emit_interface_removal_context() {
        let idx_no_del = DiffIndex::parse(SAMPLE_DIFF, &[]);
        assert_eq!(idx_no_del.render_deleted_context(), None);

        let del_diff = "\
diff --git a/src/legacy_api.rs b/src/legacy_api.rs
deleted file mode 100644
--- a/src/legacy_api.rs
+++ /dev/null
@@ -1,4 +0,0 @@
-pub fn legacy_verify(id: &str) -> bool {
-    !id.is_empty()
-}
-pub struct LegacyHandle;
";
        let idx = DiffIndex::parse(del_diff, &[]);
        assert_eq!(idx.deleted_files().len(), 1);
        let ctx = idx.render_deleted_context().expect("deleted context");
        assert!(ctx.contains("## Deleted Files (Interface-Removal Context)"));
        assert!(ctx.contains("`src/legacy_api.rs`"));
        assert!(ctx.contains("pub fn legacy_verify"));
        assert!(ctx.contains("pub struct LegacyHandle"));
    }
}
