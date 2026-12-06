use std::collections::BTreeSet;
use std::fmt;

use crate::limits::FactoryLimits;

pub const MAX_VISION_MARKDOWN_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_VISION_PROTECTED_PATHS: usize = 256;
pub const MAX_PROTECTED_GLOB_LEN: usize = 256;
pub const MAX_PROTECTED_GLOB_SEGMENTS: usize = 32;
pub const MAX_PROTECTED_GLOB_WILDCARDS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionProtectedPathError {
    InputTooLarge { bytes: usize, max_bytes: usize },
    TooManyPatterns { count: usize, max_patterns: usize },
    PatternTooLong { line: usize, len: usize },
    TooManySegments { line: usize, segments: usize },
    TooManyWildcards { line: usize, wildcards: usize },
    UnclosedBacktick { line: usize },
    MalformedPattern { line: usize, reason: &'static str },
}

impl fmt::Display for VisionProtectedPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge { bytes, max_bytes } => {
                write!(f, "vision markdown too large ({bytes} > {max_bytes})")
            }
            Self::TooManyPatterns {
                count,
                max_patterns,
            } => write!(
                f,
                "too many vision protected paths ({count} > {max_patterns})"
            ),
            Self::PatternTooLong { line, len } => {
                write!(
                    f,
                    "line {line}: pattern too long ({len} > {MAX_PROTECTED_GLOB_LEN})"
                )
            }
            Self::TooManySegments { line, segments } => {
                write!(
                    f,
                    "line {line}: too many segments ({segments} > {MAX_PROTECTED_GLOB_SEGMENTS})"
                )
            }
            Self::TooManyWildcards { line, wildcards } => {
                write!(
                    f,
                    "line {line}: too many wildcards ({wildcards} > {MAX_PROTECTED_GLOB_WILDCARDS})"
                )
            }
            Self::UnclosedBacktick { line } => write!(f, "line {line}: unclosed backtick"),
            Self::MalformedPattern { line, reason } => write!(f, "line {line}: {reason}"),
        }
    }
}

impl std::error::Error for VisionProtectedPathError {}

pub fn is_protected_paths_heading(heading: &str) -> bool {
    let normalized = heading.trim().trim_end_matches('#').trim();
    if normalized.is_empty() {
        return false;
    }
    let lower = normalized.to_ascii_lowercase();
    if [
        "unprotected",
        "non-protected",
        "non protected",
        "not-protected",
        "not protected",
    ]
    .iter()
    .any(|neg| lower.contains(neg))
    {
        return false;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "protected")
        || normalized.contains("수정 금지")
        || normalized.contains("수정금지")
        || normalized.contains("보호")
}

pub fn parse_vision_protected_paths(
    markdown: &str,
) -> Result<Vec<String>, VisionProtectedPathError> {
    if markdown.len() > MAX_VISION_MARKDOWN_BYTES {
        return Err(VisionProtectedPathError::InputTooLarge {
            bytes: markdown.len(),
            max_bytes: MAX_VISION_MARKDOWN_BYTES,
        });
    }
    let mut patterns = Vec::new();
    let mut seen = BTreeSet::new();
    let mut count = 0usize;
    let mut in_protected = false;
    let mut in_html_comment = false;
    let mut fence: Option<(char, usize)> = None;

    for (idx, raw_line) in markdown.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if let Some((fc, fl)) = fence {
            if trimmed.chars().take_while(|&c| c == fc).count() >= fl
                && trimmed[trimmed.chars().take_while(|&c| c == fc).count()..]
                    .trim()
                    .is_empty()
            {
                fence = None;
            } else if in_protected {
                let entry = strip_markdown_bullet(trimmed).unwrap_or(trimmed);
                push_vision_entry(entry, line_no, &mut count, &mut seen, &mut patterns)?;
            }
            continue;
        }

        let cleaned_owned = strip_html_comments(line, &mut in_html_comment);
        let cleaned = cleaned_owned.trim();
        if cleaned.is_empty() {
            continue;
        }
        if let Some(opened) = parse_fence_opener(cleaned) {
            fence = Some(opened);
            continue;
        }
        let hashes = cleaned.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && cleaned
                .as_bytes()
                .get(hashes)
                .is_none_or(|&b| matches!(b, b' ' | b'\t'))
        {
            in_protected = is_protected_paths_heading(cleaned[hashes..].trim());
            continue;
        }
        if in_protected && let Some(entry) = strip_markdown_bullet(cleaned) {
            push_vision_entry(entry, line_no, &mut count, &mut seen, &mut patterns)?;
        }
    }
    Ok(patterns)
}

fn push_vision_entry(
    entry_raw: &str,
    line_no: usize,
    count: &mut usize,
    seen: &mut BTreeSet<String>,
    patterns: &mut Vec<String>,
) -> Result<(), VisionProtectedPathError> {
    let Some(candidate) = extract_glob_candidate(entry_raw, line_no)? else {
        return Ok(());
    };
    let normalized = validate_and_normalize_protected_glob(candidate, line_no)?;
    *count = count.saturating_add(1);
    if *count > MAX_VISION_PROTECTED_PATHS {
        return Err(VisionProtectedPathError::TooManyPatterns {
            count: *count,
            max_patterns: MAX_VISION_PROTECTED_PATHS,
        });
    }
    if seen.insert(normalized.clone()) {
        patterns.push(normalized);
    }
    Ok(())
}

pub fn merge_protected_paths_into_limits(
    base_limits: &FactoryLimits,
    extra_paths: &[String],
) -> FactoryLimits {
    let mut merged = base_limits.clone();
    let mut seen: BTreeSet<String> = merged
        .protected_paths
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    for path in extra_paths {
        let trimmed = path.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            merged.protected_paths.push(trimmed.to_string());
        }
    }
    merged
}

pub fn merge_vision_protected_paths(
    base_limits: &FactoryLimits,
    vision_markdown: &str,
) -> Result<FactoryLimits, VisionProtectedPathError> {
    let globs = parse_vision_protected_paths(vision_markdown)?;
    Ok(merge_protected_paths_into_limits(base_limits, &globs))
}

fn strip_html_comments(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        if *in_comment {
            let Some(end_idx) = rest.find("-->") else {
                break;
            };
            rest = &rest[end_idx + 3..];
            *in_comment = false;
        } else if let Some(start_idx) = rest.find("<!--") {
            out.push_str(&rest[..start_idx]);
            rest = &rest[start_idx + 4..];
            *in_comment = true;
        } else {
            out.push_str(rest);
            break;
        }
    }
    out
}

fn parse_fence_opener(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    (count >= 3 && (first != '`' || !trimmed[count..].contains('`'))).then_some((first, count))
}

fn strip_markdown_bullet(trimmed: &str) -> Option<&str> {
    let first = trimmed.as_bytes().first().copied()?;
    if !matches!(first, b'-' | b'*' | b'+') {
        return None;
    }
    let rest = &trimmed[1..];
    if rest.is_empty() {
        Some("")
    } else if rest.starts_with(' ') || rest.starts_with('\t') {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn extract_glob_candidate(
    raw: &str,
    line: usize,
) -> Result<Option<&str>, VisionProtectedPathError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return Ok(None);
    }
    if trimmed.starts_with('`') {
        let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
        let rest = &trimmed[ticks..];
        let Some(close_idx) = find_closing_backticks(rest, ticks) else {
            if ticks == 2
                && (rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_whitespace()))
            {
                return Ok(None);
            }
            return Err(VisionProtectedPathError::UnclosedBacktick { line });
        };
        let inner = rest[..close_idx].trim();
        return Ok((!inner.is_empty()).then_some(inner));
    }
    const MARKERS: [&str; 12] = [
        " #", "\t#", " //", "\t//", " —", " –", " --", " - ", " (", "\t(", ": ", ":\t",
    ];
    let end = MARKERS
        .iter()
        .filter_map(|m| trimmed.find(m))
        .min()
        .unwrap_or(trimmed.len());
    let stripped = trimmed[..end].trim();
    Ok((!stripped.is_empty()).then_some(stripped))
}

fn find_closing_backticks(rest: &str, ticks: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'`' {
            let start = idx;
            while idx < bytes.len() && bytes[idx] == b'`' {
                idx += 1;
            }
            if idx - start == ticks {
                return Some(start);
            }
        } else {
            idx += 1;
        }
    }
    None
}

fn validate_and_normalize_protected_glob(
    candidate: &str,
    line: usize,
) -> Result<String, VisionProtectedPathError> {
    if candidate.len() > MAX_PROTECTED_GLOB_LEN {
        return Err(VisionProtectedPathError::PatternTooLong {
            line,
            len: candidate.len(),
        });
    }
    let bad = if candidate.bytes().any(|b| b < 0x20 || b == 0x7f) {
        Some("control_char")
    } else if candidate.contains('`') {
        Some("unexpected_backtick")
    } else if candidate.starts_with('!') {
        Some("negation_not_supported")
    } else if candidate.contains('{') || candidate.contains('}') {
        Some("brace_glob_not_supported")
    } else if candidate.contains('[') || candidate.contains(']') {
        Some("bracket_glob_not_supported")
    } else if candidate.len() >= 2
        && candidate.as_bytes()[0].is_ascii_alphabetic()
        && candidate.as_bytes()[1] == b':'
    {
        Some("absolute_path_not_allowed")
    } else {
        None
    };
    if let Some(reason) = bad {
        return Err(VisionProtectedPathError::MalformedPattern { line, reason });
    }

    let slashed = candidate.replace('\\', "/");
    if slashed.starts_with('/') {
        return Err(VisionProtectedPathError::MalformedPattern {
            line,
            reason: "absolute_path_not_allowed",
        });
    }
    let is_dir = slashed.ends_with('/');
    let mut segments: Vec<String> = Vec::new();
    for raw_seg in slashed.split('/') {
        if raw_seg.is_empty() || raw_seg == "." {
            continue;
        }
        if raw_seg == ".." {
            return Err(VisionProtectedPathError::MalformedPattern {
                line,
                reason: "parent_traversal_not_allowed",
            });
        }
        let seg = collapse_segment_stars(raw_seg);
        if seg == "**" && segments.last().is_some_and(|prev| prev == "**") {
            continue;
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        return Err(VisionProtectedPathError::MalformedPattern {
            line,
            reason: "empty_path",
        });
    }
    if is_dir && segments.last().is_some_and(|last| last != "**") {
        segments.push("**".to_string());
    }
    if segments.len() > MAX_PROTECTED_GLOB_SEGMENTS {
        return Err(VisionProtectedPathError::TooManySegments {
            line,
            segments: segments.len(),
        });
    }
    let wildcards: usize = segments
        .iter()
        .map(|s| {
            if s == "**" {
                1
            } else {
                s.bytes().filter(|&b| b == b'*' || b == b'?').count()
            }
        })
        .sum();
    if wildcards > MAX_PROTECTED_GLOB_WILDCARDS {
        return Err(VisionProtectedPathError::TooManyWildcards { line, wildcards });
    }
    Ok(segments.join("/"))
}

fn collapse_segment_stars(raw_seg: &str) -> String {
    if raw_seg == "**" {
        return "**".to_string();
    }
    let mut out = String::with_capacity(raw_seg.len());
    let mut prev_star = false;
    for ch in raw_seg.chars() {
        if ch != '*' || !prev_star {
            out.push(ch);
        }
        prev_star = ch == '*';
    }
    out
}
