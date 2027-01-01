use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffSource {
    Staged,
    Base(String),
    Range(String),
    DiffFile(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HunkLine {
    Context { line_no: usize, text: String },
    Added { line_no: usize, text: String },
    Removed { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<HunkLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactSynthesizedContent {
    pub content: String,
    pub synthetic_to_original: Vec<Option<usize>>,
    pub added_synthetic_lines: BTreeSet<usize>,
}

impl CompactSynthesizedContent {
    pub fn original_line(&self, synthetic_line: usize) -> Option<usize> {
        synthetic_line
            .checked_sub(1)
            .and_then(|idx| self.synthetic_to_original.get(idx))
            .copied()
            .flatten()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub status: FileStatus,
    pub is_binary: bool,
    pub hunks: Vec<DiffHunk>,
}

impl FileDiff {
    pub fn target_path(&self) -> Option<&str> {
        self.new_path.as_deref().or(self.old_path.as_deref())
    }

    pub fn added_line_numbers(&self) -> BTreeSet<usize> {
        let mut set = BTreeSet::new();
        for hunk in &self.hunks {
            for line in &hunk.lines {
                if let HunkLine::Added { line_no, .. } = line {
                    set.insert(*line_no);
                }
            }
        }
        set
    }

    pub fn added_lines(&self) -> Vec<(usize, &str)> {
        let mut entries = Vec::new();
        for hunk in &self.hunks {
            for line in &hunk.lines {
                if let HunkLine::Added { line_no, text } = line {
                    entries.push((*line_no, text.as_str()));
                }
            }
        }
        entries
    }

    pub fn has_added_lines(&self) -> bool {
        self.hunks.iter().any(|hunk| {
            hunk.lines
                .iter()
                .any(|line| matches!(line, HunkLine::Added { .. }))
        })
    }

    pub fn synthesize_content(&self) -> String {
        let mut max_line = 0usize;
        let mut by_line: BTreeMap<usize, &str> = BTreeMap::new();
        for hunk in &self.hunks {
            for line in &hunk.lines {
                match line {
                    HunkLine::Added { line_no, text } | HunkLine::Context { line_no, text } => {
                        max_line = max_line.max(*line_no);
                        by_line.insert(*line_no, text.as_str());
                    }
                    HunkLine::Removed { .. } => {}
                }
            }
        }
        if max_line == 0 {
            return String::new();
        }
        let mut out = String::new();
        for line_no in 1..=max_line {
            if let Some(text) = by_line.get(&line_no) {
                out.push_str(text);
            }
            if line_no < max_line {
                out.push('\n');
            }
        }
        out
    }

    pub fn synthesize_compact_content(&self) -> Option<CompactSynthesizedContent> {
        let mut by_line: BTreeMap<usize, Vec<(&str, bool)>> = BTreeMap::new();
        for hunk in &self.hunks {
            for line in &hunk.lines {
                match line {
                    HunkLine::Added { line_no, text } if *line_no > 0 => {
                        let entry = by_line.entry(*line_no).or_default();
                        if *line_no == usize::MAX {
                            entry.push((text.as_str(), true));
                        } else {
                            entry.clear();
                            entry.push((text.as_str(), true));
                        }
                    }
                    HunkLine::Context { line_no, text } if *line_no > 0 => {
                        let entry = by_line.entry(*line_no).or_default();
                        if *line_no == usize::MAX {
                            entry.push((text.as_str(), false));
                        } else {
                            entry.clear();
                            entry.push((text.as_str(), false));
                        }
                    }
                    _ => {}
                }
            }
        }
        if by_line.is_empty() {
            return None;
        }

        let mut content = String::new();
        let mut synthetic_to_original: Vec<Option<usize>> = Vec::new();
        let mut added_synthetic_lines = BTreeSet::new();
        let mut prev_orig: Option<usize> = None;

        for (orig_line, entries) in by_line {
            let needs_gap = match prev_orig {
                None => orig_line > 1,
                Some(prev) => orig_line > prev.saturating_add(1),
            };
            if needs_gap {
                if !synthetic_to_original.is_empty() {
                    content.push('\n');
                }
                synthetic_to_original.push(None);
            }
            for (text, is_added) in entries {
                if !synthetic_to_original.is_empty() {
                    content.push('\n');
                }
                content.push_str(text);
                synthetic_to_original.push(Some(orig_line));
                if is_added {
                    added_synthetic_lines.insert(synthetic_to_original.len());
                }
            }
            prev_orig = Some(orig_line);
        }

        Some(CompactSynthesizedContent {
            content,
            synthetic_to_original,
            added_synthetic_lines,
        })
    }
}

pub fn load_diff_text(repo_root: &Path, source: &DiffSource) -> Result<String, String> {
    match source {
        DiffSource::Staged => run_git(
            repo_root,
            &[
                "-c",
                "core.quotepath=false",
                "diff",
                "--cached",
                "--unified=3",
                "--no-ext-diff",
                "--no-color",
            ],
        ),
        DiffSource::Base(git_ref) => {
            validate_git_ref_arg(git_ref, "--base")?;
            let merge_base = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "merge-base",
                    git_ref.as_str(),
                    "HEAD",
                ],
            )?;
            let base_sha = merge_base.trim();
            if base_sha.is_empty() {
                return Err(format!(
                    "git merge-base returned empty output for {git_ref}"
                ));
            }
            run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "diff",
                    "--unified=3",
                    "--no-ext-diff",
                    "--no-color",
                    base_sha,
                ],
            )
        }
        DiffSource::Range(range) => {
            validate_git_ref_arg(range, "--diff")?;
            run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "diff",
                    "--unified=3",
                    "--no-ext-diff",
                    "--no-color",
                    range.as_str(),
                ],
            )
        }
        DiffSource::DiffFile(path) => fs::read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|err| format!("failed to read {}: {err}", path.display())),
    }
}

pub fn load_file_content(
    repo_root: &Path,
    source: &DiffSource,
    file_diff: &FileDiff,
) -> Option<String> {
    if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
        return None;
    }
    let rel_path = file_diff.new_path.as_deref()?;
    let candidate = match source {
        DiffSource::Staged => run_git(
            repo_root,
            &[
                "-c",
                "core.quotepath=false",
                "show",
                &format!(":{rel_path}"),
            ],
        )
        .ok(),
        DiffSource::Base(_) => fs::read_to_string(repo_root.join(rel_path)).ok(),
        DiffSource::Range(range) => load_range_target_content(repo_root, range, rel_path)
            .or_else(|| fs::read_to_string(repo_root.join(rel_path)).ok()),
        DiffSource::DiffFile(_) => fs::read(repo_root.join(rel_path))
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
    };

    if let Some(content) = candidate
        && content_matches_added_lines(&content, file_diff)
    {
        return Some(content);
    }

    let synthesized = file_diff.synthesize_content();
    if synthesized.is_empty() {
        None
    } else {
        Some(synthesized)
    }
}

fn range_right_ref(repo_root: &Path, range: &str) -> Option<String> {
    if let Some((_, right)) = range.split_once("...") {
        return Some(if right.is_empty() { "HEAD" } else { right }.to_string());
    }
    if let Some((_, right)) = range.split_once("..") {
        return Some(if right.is_empty() { "HEAD" } else { right }.to_string());
    }
    let candidate = range.strip_suffix("^!").unwrap_or(range);
    run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{candidate}^{{commit}}"),
        ],
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

fn load_range_target_content(repo_root: &Path, range: &str, rel_path: &str) -> Option<String> {
    let right_ref = range_right_ref(repo_root, range)?;
    run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "show",
            &format!("{right_ref}:{rel_path}"),
        ],
    )
    .ok()
}

pub fn load_source_tree_rs_files(
    repo_root: &Path,
    source: &DiffSource,
    dir_rel: &str,
    require_test_hint: bool,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    match source {
        DiffSource::Staged => {
            if let Ok(list) = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "ls-files",
                    "-z",
                    "--",
                    dir_rel,
                ],
            ) {
                let paths: Vec<String> = list
                    .split('\0')
                    .filter(|p| p.ends_with(".rs"))
                    .map(ToString::to_string)
                    .collect();
                load_git_batch_blobs(repo_root, "", &paths, require_test_hint, false, &mut out);
            }
        }
        DiffSource::Base(_) => {
            if let Ok(list) = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "ls-files",
                    "-z",
                    "--",
                    dir_rel,
                ],
            ) {
                for raw_path in list.split('\0').filter(|p| p.ends_with(".rs")) {
                    let full = repo_root.join(raw_path);
                    let Ok(meta) = fs::symlink_metadata(&full) else {
                        continue;
                    };
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        continue;
                    }
                    let Ok(content) = fs::read_to_string(&full) else {
                        continue;
                    };
                    if require_test_hint && !content.contains("test") {
                        continue;
                    }
                    out.insert(raw_path.replace('\\', "/"), content);
                }
            }
        }
        DiffSource::Range(range) => {
            let right_ref = range_right_ref(repo_root, range).unwrap_or_else(|| "HEAD".to_string());
            if let Ok(list) = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "ls-tree",
                    "-r",
                    "-z",
                    "--name-only",
                    &right_ref,
                    "--",
                    dir_rel,
                ],
            ) {
                let paths: Vec<String> = list
                    .split('\0')
                    .filter(|p| p.ends_with(".rs"))
                    .map(ToString::to_string)
                    .collect();
                load_git_batch_blobs(
                    repo_root,
                    &right_ref,
                    &paths,
                    require_test_hint,
                    false,
                    &mut out,
                );
            }
        }
        DiffSource::DiffFile(_) => {
            load_disk_rs_files(
                repo_root,
                &repo_root.join(dir_rel),
                dir_rel,
                require_test_hint,
                &mut out,
            );
        }
    }
    out
}

pub fn load_git_batch_blobs_map_lossy(
    repo_root: &Path,
    rev_prefix: &str,
    paths: &[String],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    load_git_batch_blobs(repo_root, rev_prefix, paths, false, true, &mut out);
    out
}

fn load_git_batch_blobs(
    repo_root: &Path,
    rev_prefix: &str,
    paths: &[String],
    require_test_hint: bool,
    lossy_utf8: bool,
    out: &mut BTreeMap<String, String>,
) {
    if paths.is_empty() {
        return;
    }
    let mut child = match Command::new("git")
        .current_dir(repo_root)
        .args(["-c", "core.quotepath=false", "cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let specs: Vec<String> = paths
        .iter()
        .map(|p| format!("{rev_prefix}:{p}\n"))
        .collect();
    let writer = child.stdin.take().map(|mut stdin| {
        thread::spawn(move || {
            for spec in specs {
                if stdin.write_all(spec.as_bytes()).is_err() {
                    break;
                }
            }
        })
    });
    let Ok(output) = child.wait_with_output() else {
        if let Some(handle) = writer {
            let _ = handle.join();
        }
        return;
    };
    if let Some(handle) = writer {
        let _ = handle.join();
    }
    if !output.status.success() {
        return;
    }

    let buf = &output.stdout;
    let mut cursor = 0usize;
    for path in paths {
        let Some(nl_rel) = buf[cursor..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let header = std::str::from_utf8(&buf[cursor..cursor + nl_rel]).unwrap_or("");
        cursor += nl_rel + 1;
        if header.ends_with(" missing") {
            continue;
        }
        let parts: Vec<&str> = header.split_whitespace().collect();
        if parts.len() < 3 {
            break;
        }
        let Ok(size) = parts[2].parse::<usize>() else {
            break;
        };
        if cursor + size > buf.len() {
            break;
        }
        let blob_bytes = &buf[cursor..cursor + size];
        cursor += size;
        if buf.get(cursor) == Some(&b'\n') {
            cursor += 1;
        }
        if parts[1] != "blob" {
            continue;
        }
        let content = if lossy_utf8 {
            String::from_utf8_lossy(blob_bytes).into_owned()
        } else {
            let Ok(text) = std::str::from_utf8(blob_bytes) else {
                continue;
            };
            text.to_string()
        };
        if require_test_hint && !content.contains("test") {
            continue;
        }
        out.insert(path.replace('\\', "/"), content);
    }
}

fn load_disk_rs_files(
    repo_root: &Path,
    dir: &Path,
    dir_rel: &str,
    require_test_hint: bool,
    out: &mut BTreeMap<String, String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let expected_prefix = format!("{}/", dir_rel.trim_end_matches('/'));
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            load_disk_rs_files(repo_root, &path, dir_rel, require_test_hint, out);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let Ok(rel) = path.strip_prefix(repo_root) else {
            continue;
        };
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !rel_str.starts_with(&expected_prefix) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        if require_test_hint && !content.contains("test") {
            continue;
        }
        out.insert(rel_str, content);
    }
}

pub(crate) fn content_matches_added_lines(content: &str, file_diff: &FileDiff) -> bool {
    let lines: Vec<&str> = content.split('\n').map(strip_cr).collect();
    for (line_no, expected) in file_diff.added_lines() {
        let Some(actual) = line_no.checked_sub(1).and_then(|idx| lines.get(idx)) else {
            return false;
        };
        if *actual != expected {
            return false;
        }
    }
    true
}

pub(crate) fn validate_git_ref_arg(value: &str, flag: &str) -> Result<(), String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("invalid {flag} value: {value:?}"));
    }
    Ok(())
}

pub(crate) fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(args)
        .output()
        .map_err(|err| format!("failed to execute git: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git {} failed (exit {:?}): {}",
            args.join(" "),
            output.status.code(),
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn parse_unified_diff(input: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<FileDiff> = None;
    let mut current_hunk: Option<DiffHunk> = None;
    let mut new_line_no = 0usize;
    let mut remaining_old = 0usize;
    let mut remaining_new = 0usize;

    let flush_hunk = |file: &mut Option<FileDiff>, hunk: &mut Option<DiffHunk>| {
        if let (Some(f), Some(h)) = (file.as_mut(), hunk.take()) {
            f.hunks.push(h);
        }
    };

    let flush_file =
        |files: &mut Vec<FileDiff>, file: &mut Option<FileDiff>, hunk: &mut Option<DiffHunk>| {
            flush_hunk(file, hunk);
            if let Some(f) = file.take() {
                files.push(f);
            }
        };

    for raw_line in input.split('\n') {
        let line = strip_cr(raw_line);

        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_file(&mut files, &mut current, &mut current_hunk);
            let (old_path, new_path) = parse_diff_git_paths(rest);
            current = Some(FileDiff {
                old_path,
                new_path,
                status: FileStatus::Modified,
                is_binary: false,
                hunks: Vec::new(),
            });
            remaining_old = 0;
            remaining_new = 0;
            continue;
        }

        if let Some(in_hunk) = current_hunk.as_mut()
            && (remaining_old > 0 || remaining_new > 0)
        {
            if let Some(added) = line.strip_prefix('+') {
                in_hunk.lines.push(HunkLine::Added {
                    line_no: new_line_no,
                    text: added.to_string(),
                });
                new_line_no = new_line_no.saturating_add(1);
                remaining_new = remaining_new.saturating_sub(1);
                continue;
            }
            if let Some(removed) = line.strip_prefix('-') {
                in_hunk.lines.push(HunkLine::Removed {
                    text: removed.to_string(),
                });
                remaining_old = remaining_old.saturating_sub(1);
                continue;
            }
            if let Some(context) = line.strip_prefix(' ') {
                in_hunk.lines.push(HunkLine::Context {
                    line_no: new_line_no,
                    text: context.to_string(),
                });
                new_line_no = new_line_no.saturating_add(1);
                remaining_old = remaining_old.saturating_sub(1);
                remaining_new = remaining_new.saturating_sub(1);
                continue;
            }
            if line.starts_with("\\ No newline at end of file") {
                continue;
            }
            if line.is_empty() {
                in_hunk.lines.push(HunkLine::Context {
                    line_no: new_line_no,
                    text: String::new(),
                });
                new_line_no = new_line_no.saturating_add(1);
                remaining_old = remaining_old.saturating_sub(1);
                remaining_new = remaining_new.saturating_sub(1);
                continue;
            }
        }

        if let Some(header_rest) = line.strip_prefix("--- ") {
            let starts_standalone_file = current
                .as_ref()
                .is_none_or(|f| !f.hunks.is_empty() || current_hunk.is_some());
            if starts_standalone_file {
                flush_file(&mut files, &mut current, &mut current_hunk);
                current = Some(FileDiff {
                    old_path: None,
                    new_path: None,
                    status: FileStatus::Modified,
                    is_binary: false,
                    hunks: Vec::new(),
                });
            }
            if let Some(file) = current.as_mut() {
                let parsed = parse_header_path(header_rest, "a/");
                if parsed.is_none() {
                    file.status = FileStatus::Added;
                }
                file.old_path = parsed;
            }
            continue;
        }

        if let Some(header_rest) = line.strip_prefix("+++ ") {
            if let Some(file) = current.as_mut() {
                let parsed = parse_header_path(header_rest, "b/");
                if parsed.is_none() {
                    file.status = FileStatus::Deleted;
                }
                file.new_path = parsed;
            }
            continue;
        }

        if line.starts_with("@@ ") {
            flush_hunk(&mut current, &mut current_hunk);
            if let Some((old_count, new_start, new_count)) = parse_hunk_header(line) {
                new_line_no = new_start;
                remaining_old = old_count;
                remaining_new = new_count;
                current_hunk = Some(DiffHunk {
                    new_start,
                    new_count,
                    lines: Vec::new(),
                });
            }
            continue;
        }

        let Some(file) = current.as_mut() else {
            continue;
        };

        if line.starts_with("new file mode ") {
            file.status = FileStatus::Added;
        } else if line.starts_with("deleted file mode ") {
            file.status = FileStatus::Deleted;
            file.new_path = None;
        } else if let Some(from) = line.strip_prefix("rename from ") {
            file.status = FileStatus::Renamed;
            file.old_path = Some(unquote_git_path(from));
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.status = FileStatus::Renamed;
            file.new_path = Some(unquote_git_path(to));
        } else if line.starts_with("Binary files ") && line.ends_with(" differ") {
            file.is_binary = true;
            update_binary_paths(file, line);
        } else if line == "GIT binary patch" {
            file.is_binary = true;
        }
    }

    flush_file(&mut files, &mut current, &mut current_hunk);
    files
}

fn update_binary_paths(file: &mut FileDiff, line: &str) {
    let Some(body) = line
        .strip_prefix("Binary files ")
        .and_then(|s| s.strip_suffix(" differ"))
    else {
        return;
    };
    let Some((left, right)) = body.split_once(" and ") else {
        return;
    };
    let old_p = parse_header_path(left, "a/");
    let new_p = parse_header_path(right, "b/");
    if old_p.is_none() {
        file.status = FileStatus::Added;
    } else if new_p.is_none() {
        file.status = FileStatus::Deleted;
    }
    file.old_path = old_p;
    file.new_path = new_p;
}

fn parse_diff_git_paths(rest: &str) -> (Option<String>, Option<String>) {
    if rest.starts_with('"')
        && let Some((first, after_first)) = take_quoted_token(rest)
    {
        let after_first = after_first.trim_start();
        let second = if after_first.starts_with('"') {
            take_quoted_token(after_first).map(|(s, _)| s)
        } else {
            Some(after_first.to_string())
        };
        return (
            strip_prefix_path(&first, "a/"),
            second.and_then(|s| strip_prefix_path(&s, "b/")),
        );
    }
    if let Some((left, right)) = rest.split_once(" b/") {
        return (strip_prefix_path(left, "a/"), Some(right.to_string()));
    }
    (None, None)
}

fn parse_header_path(raw: &str, prefix: &str) -> Option<String> {
    let trimmed = raw.split('\t').next().unwrap_or(raw).trim();
    if trimmed == "/dev/null" {
        return None;
    }
    let unquoted = unquote_git_path(trimmed);
    strip_prefix_path(&unquoted, prefix)
}

fn strip_prefix_path(path: &str, prefix: &str) -> Option<String> {
    if path == "/dev/null" {
        return None;
    }
    Some(path.strip_prefix(prefix).unwrap_or(path).to_string())
}

fn unquote_git_path(raw: &str) -> String {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return unescape_c_quoted(&raw[1..raw.len() - 1]);
    }
    raw.to_string()
}

fn take_quoted_token(s: &str) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    let mut escaped = false;
    while i < bytes.len() {
        if escaped {
            escaped = false;
        } else if bytes[i] == b'\\' {
            escaped = true;
        } else if bytes[i] == b'"' {
            let inner = &s[1..i];
            return Some((unescape_c_quoted(inner), &s[i + 1..]));
        }
        i += 1;
    }
    None
}

fn unescape_c_quoted(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                }
                b'"' => {
                    out.push(b'"');
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b'0'..=b'7' => {
                    let mut val = 0u8;
                    let mut consumed = 0;
                    while consumed < 3 && i + 1 + consumed < bytes.len() {
                        let b = bytes[i + 1 + consumed];
                        if (b'0'..=b'7').contains(&b) {
                            val = val.wrapping_mul(8).wrapping_add(b - b'0');
                            consumed += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(val);
                    i += 1 + consumed;
                }
                other => {
                    out.push(other);
                    i += 2;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_count = parse_range_count(old_part)?;
    let (new_start, new_count) = parse_range_start_count(new_part)?;
    Some((old_count, new_start, new_count))
}

fn parse_range_count(part: &str) -> Option<usize> {
    if let Some((_, count)) = part.split_once(',') {
        count.parse().ok()
    } else {
        part.parse::<usize>().ok()?;
        Some(1)
    }
}

fn parse_range_start_count(part: &str) -> Option<(usize, usize)> {
    if let Some((start, count)) = part.split_once(',') {
        Some((start.parse().ok()?, count.parse().ok()?))
    } else {
        Some((part.parse().ok()?, 1))
    }
}

pub fn strip_cr(line: &str) -> &str {
    line.strip_suffix('\r').unwrap_or(line)
}
