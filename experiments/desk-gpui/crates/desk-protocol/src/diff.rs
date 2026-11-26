use crate::types::{DiffChange, DiffFile, DiffResult};

/// Classification of a line inside a unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Addition,
    Deletion,
    NoNewlineMeta,
}

/// One line inside a parsed unified diff hunk with 1-based line numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u64>,
    pub new_line: Option<u64>,
    pub content: String,
}

/// A parsed `@@ -old +new @@` hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub header: String,
    pub old_start: u64,
    pub old_count: u64,
    pub new_start: u64,
    pub new_count: u64,
    pub section_heading: Option<String>,
    pub lines: Vec<DiffLine>,
}

/// Structured representation of a [`DiffFile`] unified patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFilePatch {
    pub path: String,
    pub previous_path: Option<String>,
    pub change: DiffChange,
    pub binary: bool,
    pub additions: u64,
    pub deletions: u64,
    pub headers: Vec<String>,
    pub hunks: Vec<DiffHunk>,
}

/// Flattened row representation suitable for virtualized `uniform_list` UI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualDiffRow {
    FileHeader {
        file_index: usize,
        path: String,
        previous_path: Option<String>,
        change: DiffChange,
        additions: u64,
        deletions: u64,
        binary: bool,
    },
    BinaryNotice {
        file_index: usize,
        path: String,
    },
    HunkHeader {
        file_index: usize,
        hunk_index: usize,
        header: String,
    },
    Line {
        file_index: usize,
        hunk_index: usize,
        line_index: usize,
        kind: DiffLineKind,
        old_line: Option<u64>,
        new_line: Option<u64>,
        content: String,
    },
}

struct ActiveHunk {
    hunk: DiffHunk,
    remaining_old: u64,
    remaining_new: u64,
    next_old_line: u64,
    next_new_line: u64,
}

/// Parses a raw unified patch string into leading file headers and structured hunks.
pub fn parse_unified_patch(patch: &str) -> (Vec<String>, Vec<DiffHunk>) {
    let mut headers = Vec::new();
    let mut hunks = Vec::new();
    let mut active: Option<ActiveHunk> = None;

    for raw_line in patch.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if let Some(current) = active.as_mut()
            && (current.remaining_old > 0 || current.remaining_new > 0)
        {
            if let Some(rest) = line.strip_prefix(' ') {
                current.hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(current.next_old_line),
                    new_line: Some(current.next_new_line),
                    content: rest.to_string(),
                });
                current.next_old_line += 1;
                current.next_new_line += 1;
                current.remaining_old = current.remaining_old.saturating_sub(1);
                current.remaining_new = current.remaining_new.saturating_sub(1);
                continue;
            }
            if let Some(rest) = line.strip_prefix('+') {
                current.hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Addition,
                    old_line: None,
                    new_line: Some(current.next_new_line),
                    content: rest.to_string(),
                });
                current.next_new_line += 1;
                current.remaining_new = current.remaining_new.saturating_sub(1);
                continue;
            }
            if let Some(rest) = line.strip_prefix('-') {
                current.hunk.lines.push(DiffLine {
                    kind: DiffLineKind::Deletion,
                    old_line: Some(current.next_old_line),
                    new_line: None,
                    content: rest.to_string(),
                });
                current.next_old_line += 1;
                current.remaining_old = current.remaining_old.saturating_sub(1);
                continue;
            }
            if line.starts_with('\\') {
                current.hunk.lines.push(DiffLine {
                    kind: DiffLineKind::NoNewlineMeta,
                    old_line: None,
                    new_line: None,
                    content: line.to_string(),
                });
                continue;
            }
        }

        if let Some(mut finished) = active.take() {
            if line.starts_with('\\') {
                finished.hunk.lines.push(DiffLine {
                    kind: DiffLineKind::NoNewlineMeta,
                    old_line: None,
                    new_line: None,
                    content: line.to_string(),
                });
                hunks.push(finished.hunk);
                continue;
            }
            hunks.push(finished.hunk);
        }

        if let Some(parsed_header) = parse_hunk_header(line) {
            active = Some(parsed_header);
        } else if hunks.is_empty() {
            headers.push(line.to_string());
        }
    }

    if let Some(finished) = active {
        hunks.push(finished.hunk);
    }

    (headers, hunks)
}

/// Parses a single [`DiffFile`] into structured headers and hunks.
pub fn parse_diff_file(file: &DiffFile) -> ParsedFilePatch {
    let (headers, hunks) = if file.binary {
        (Vec::new(), Vec::new())
    } else {
        parse_unified_patch(&file.patch)
    };
    ParsedFilePatch {
        path: file.path.clone(),
        previous_path: file.previous_path.clone(),
        change: file.change,
        binary: file.binary,
        additions: file.additions,
        deletions: file.deletions,
        headers,
        hunks,
    }
}

/// Parses all files in a [`DiffResult`] into structured patches.
pub fn parse_diff_result(result: &DiffResult) -> Vec<ParsedFilePatch> {
    result.files.iter().map(parse_diff_file).collect()
}

/// Flattens a [`DiffResult`] into contiguous [`VirtualDiffRow`] items for virtualized UI lists.
pub fn flatten_diff(result: &DiffResult) -> Vec<VirtualDiffRow> {
    let mut rows = Vec::new();
    for (file_index, file) in result.files.iter().enumerate() {
        let parsed = parse_diff_file(file);
        rows.push(VirtualDiffRow::FileHeader {
            file_index,
            path: parsed.path.clone(),
            previous_path: parsed.previous_path,
            change: parsed.change,
            additions: parsed.additions,
            deletions: parsed.deletions,
            binary: parsed.binary,
        });
        if parsed.binary {
            rows.push(VirtualDiffRow::BinaryNotice {
                file_index,
                path: parsed.path,
            });
            continue;
        }
        for (hunk_index, hunk) in parsed.hunks.into_iter().enumerate() {
            rows.push(VirtualDiffRow::HunkHeader {
                file_index,
                hunk_index,
                header: hunk.header,
            });
            for (line_index, line) in hunk.lines.into_iter().enumerate() {
                rows.push(VirtualDiffRow::Line {
                    file_index,
                    hunk_index,
                    line_index,
                    kind: line.kind,
                    old_line: line.old_line,
                    new_line: line.new_line,
                    content: line.content,
                });
            }
        }
    }
    rows
}

fn parse_hunk_header(line: &str) -> Option<ActiveHunk> {
    let after_open = line.strip_prefix("@@ ")?;
    let end_idx = after_open.find(" @@")?;
    let ranges = &after_open[..end_idx];
    let trailing = after_open[end_idx + 3..].trim();
    let section_heading = if trailing.is_empty() {
        None
    } else {
        Some(trailing.to_string())
    };

    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    if parts.next().is_some() {
        return None;
    }

    let (old_start, old_count) = parse_range(old_part)?;
    let (new_start, new_count) = parse_range(new_part)?;

    Some(ActiveHunk {
        hunk: DiffHunk {
            header: line.to_string(),
            old_start,
            old_count,
            new_start,
            new_count,
            section_heading,
            lines: Vec::with_capacity((old_count + new_count) as usize),
        },
        remaining_old: old_count,
        remaining_new: new_count,
        next_old_line: old_start,
        next_new_line: new_start,
    })
}

fn parse_range(spec: &str) -> Option<(u64, u64)> {
    if let Some((start_s, count_s)) = spec.split_once(',') {
        let start = start_s.parse::<u64>().ok()?;
        let count = count_s.parse::<u64>().ok()?;
        Some((start, count))
    } else {
        let start = spec.parse::<u64>().ok()?;
        Some((start, 1))
    }
}
