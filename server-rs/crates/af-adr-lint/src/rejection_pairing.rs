use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::Violation;
use crate::diff::{DiffSource, FileDiff, FileStatus, load_source_tree_rs_files};
use crate::lexer::{ByteRange, Language, LexedFile, lex_source};
use crate::text::{
    DESK_SERVER_SRC_PREFIXES, desk_server_src_relative, first_added_in_span, is_word_end,
    is_word_start,
};

const DESK_SERVER_TESTS_PREFIX: &str = "server-rs/crates/af-desk-server/tests/";

const FOUR_XX_VARIANTS: [&str; 29] = [
    "BAD_REQUEST",
    "UNAUTHORIZED",
    "PAYMENT_REQUIRED",
    "FORBIDDEN",
    "NOT_FOUND",
    "METHOD_NOT_ALLOWED",
    "NOT_ACCEPTABLE",
    "PROXY_AUTHENTICATION_REQUIRED",
    "REQUEST_TIMEOUT",
    "CONFLICT",
    "GONE",
    "LENGTH_REQUIRED",
    "PRECONDITION_FAILED",
    "PAYLOAD_TOO_LARGE",
    "URI_TOO_LONG",
    "UNSUPPORTED_MEDIA_TYPE",
    "RANGE_NOT_SATISFIABLE",
    "EXPECTATION_FAILED",
    "IM_A_TEAPOT",
    "MISDIRECTED_REQUEST",
    "UNPROCESSABLE_ENTITY",
    "LOCKED",
    "FAILED_DEPENDENCY",
    "TOO_EARLY",
    "UPGRADE_REQUIRED",
    "PRECONDITION_REQUIRED",
    "TOO_MANY_REQUESTS",
    "REQUEST_HEADER_FIELDS_TOO_LARGE",
    "UNAVAILABLE_FOR_LEGAL_REASONS",
];

const ASSERT_MACROS: [&str; 7] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_matches",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

struct AddedRejection {
    path: String,
    line: usize,
    code: String,
}

pub fn check_rejection_test_pairing(
    repo_root: Option<(&Path, &DiffSource)>,
    loaded_files: &[(&FileDiff, Option<&str>)],
    extra_files: Option<&BTreeMap<String, String>>,
    violations: &mut Vec<Violation>,
) {
    let mut added_rejections = Vec::new();
    let mut diff_overlay: BTreeMap<String, Option<String>> = BTreeMap::new();

    for (file_diff, content) in loaded_files {
        if file_diff.status == FileStatus::Deleted {
            if let Some(old_path) = file_diff.old_path.as_deref() {
                diff_overlay.insert(normalize_path(old_path), None);
            }
            continue;
        }
        if file_diff.status == FileStatus::Renamed
            && let Some(old_path) = file_diff.old_path.as_deref()
        {
            diff_overlay.insert(normalize_path(old_path), None);
        }
        let Some(new_path) = file_diff.new_path.as_deref() else {
            continue;
        };
        let norm_path = normalize_path(new_path);
        if let Some(src) = content {
            diff_overlay.insert(norm_path.clone(), Some((*src).to_string()));
        }
        if file_diff.is_binary || !is_desk_server_prod_src(&norm_path) {
            continue;
        }
        let added_lines = file_diff.added_line_numbers();
        if added_lines.is_empty() {
            continue;
        }
        let Some(src) = content else {
            continue;
        };
        collect_added_rejections(&norm_path, src, &added_lines, &mut added_rejections);
    }

    if added_rejections.is_empty() {
        return;
    }

    let tested_codes = collect_tested_codes(repo_root, &diff_overlay, extra_files);

    for rejection in added_rejections {
        if !tested_codes.contains(&rejection.code) {
            violations.push(Violation {
                rule: "ADR-0001-REJECTION-TEST-PAIRING",
                path: rejection.path,
                line: rejection.line,
                message: format!(
                    "newly added 4xx rejection code \"{}\" must have a matching negative test assertion in server-rs/crates/af-desk-server/tests/** or #[cfg(test)]",
                    rejection.code
                ),
            });
        }
    }
}

fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

fn is_desk_server_src(path: &str) -> bool {
    desk_server_src_relative(path).is_some() && path.ends_with(".rs")
}

fn is_desk_server_src_test_file(path: &str) -> bool {
    is_desk_server_src(path)
        && desk_server_src_relative(path).is_some_and(|relative| {
            path.ends_with("/tests.rs")
                || relative.contains("/tests/")
                || relative.starts_with("tests/")
        })
}

fn is_desk_server_prod_src(path: &str) -> bool {
    is_desk_server_src(path) && !is_desk_server_src_test_file(path)
}

fn is_desk_server_test(path: &str) -> bool {
    (path.starts_with(DESK_SERVER_TESTS_PREFIX) && path.ends_with(".rs"))
        || is_desk_server_src_test_file(path)
}

fn collect_added_rejections(
    path: &str,
    src: &str,
    added_lines: &BTreeSet<usize>,
    out: &mut Vec<AddedRejection>,
) {
    let lexed = lex_source(Language::Rust, src);
    let const_map = collect_same_file_str_consts(&lexed);
    let bytes = lexed.code_no_strings.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'(' {
            i += 1;
            continue;
        }
        let open_paren = i;
        let Some(close_paren) = find_matching_delim(bytes, open_paren, b'(', b')') else {
            i += 1;
            continue;
        };
        if is_offset_in_test_ranges(&lexed, open_paren) {
            i += 1;
            continue;
        }
        let start_line = lexed.line_of_offset(open_paren);
        let end_line = lexed.line_of_offset(close_paren);
        if let Some(report_line) = first_added_in_span(start_line, end_line, added_lines) {
            let args = split_top_level_ranges(&lexed.code_no_strings, open_paren + 1, close_paren);
            if args.len() >= 2 {
                let (arg0_start, arg0_end) = args[0];
                let (arg1_start, arg1_end) = args[1];
                if is_4xx_status_code(&lexed.code_no_strings[arg0_start..arg0_end])
                    && let Some(code) =
                        extract_code_argument(&lexed, &const_map, arg1_start, arg1_end)
                    && is_error_code_token(&code)
                {
                    out.push(AddedRejection {
                        path: path.to_string(),
                        line: report_line,
                        code,
                    });
                }
            }
        }
        i += 1;
    }
}

fn collect_same_file_str_consts(lexed: &LexedFile) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let src = &lexed.code_no_strings;
    let bytes = src.as_bytes();
    let mut i = 0usize;

    while i + 5 < bytes.len() {
        if &bytes[i..i + 5] == b"const" && is_word_start(bytes, i) && is_word_end(bytes, i + 5) {
            let mut pos = i + 5;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            let ident_start = pos;
            while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') {
                pos += 1;
            }
            if pos > ident_start {
                let ident = &src[ident_start..pos];
                let mut eq_pos = pos;
                while eq_pos < bytes.len() && bytes[eq_pos] != b'=' && bytes[eq_pos] != b';' {
                    eq_pos += 1;
                }
                if bytes.get(eq_pos) == Some(&b'=') {
                    let rhs_start = eq_pos + 1;
                    let mut semi_pos = rhs_start;
                    while semi_pos < bytes.len() && bytes[semi_pos] != b';' {
                        semi_pos += 1;
                    }
                    if bytes.get(semi_pos) == Some(&b';')
                        && let Some(val) = extract_exact_string_literal(lexed, rhs_start, semi_pos)
                        && !val.is_empty()
                    {
                        map.insert(ident.to_string(), val);
                    }
                }
            }
            i = pos;
            continue;
        }
        i += 1;
    }
    map
}

fn extract_code_argument(
    lexed: &LexedFile,
    const_map: &BTreeMap<String, String>,
    start: usize,
    end: usize,
) -> Option<String> {
    if let Some(lit) = extract_exact_string_literal(lexed, start, end) {
        return Some(lit);
    }
    let ident = lexed.code_only.get(start..end)?.trim();
    if !ident.is_empty()
        && ident
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return const_map.get(ident).cloned();
    }
    None
}

fn find_matching_delim(bytes: &[u8], open_pos: usize, open_ch: u8, close_ch: u8) -> Option<usize> {
    if bytes.get(open_pos) != Some(&open_ch) {
        return None;
    }
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut i = open_pos;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren_depth += 1,
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                if close_ch == b')' && paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
                    return Some(i);
                }
            }
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                if close_ch == b']' && paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
                    return Some(i);
                }
            }
            b'{' => brace_depth += 1,
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                if close_ch == b'}' && paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_top_level_ranges(src: &str, start: usize, end: usize) -> Vec<(usize, usize)> {
    let bytes = src.as_bytes();
    let mut ranges = Vec::new();
    let mut seg_start = start;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut i = start;

    while i < end {
        match bytes[i] {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b',' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                ranges.push((seg_start, i));
                seg_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    ranges.push((seg_start, end));
    ranges
}

fn is_error_code_token(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && code.bytes().any(|b| b.is_ascii_alphabetic())
}

fn is_4xx_status_code(arg0: &str) -> bool {
    let compact: String = arg0.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Some((prefix, variant)) = compact.rsplit_once("StatusCode::") else {
        return false;
    };
    if !prefix.is_empty() && !prefix.ends_with("::") {
        return false;
    }
    FOUR_XX_VARIANTS.contains(&variant)
}

fn extract_exact_string_literal(lexed: &LexedFile, start: usize, end: usize) -> Option<String> {
    let slice = lexed.code_only.get(start..end)?;
    let leading_ws = slice.len() - slice.trim_start().len();
    let trailing_ws = slice.len() - slice.trim_end().len();
    let trimmed_start = start + leading_ws;
    let trimmed_end = end.saturating_sub(trailing_ws);
    if trimmed_start >= trimmed_end {
        return None;
    }
    let lit = lexed
        .strings
        .iter()
        .find(|s| s.start_byte == trimmed_start && s.end_byte == trimmed_end)?;
    Some(lit.value.clone())
}

fn is_offset_in_test_ranges(lexed: &LexedFile, offset: usize) -> bool {
    lexed
        .test_ranges
        .iter()
        .any(|range| range.contains_offset(offset))
}

fn collect_tested_codes(
    repo_root: Option<(&Path, &DiffSource)>,
    diff_overlay: &BTreeMap<String, Option<String>>,
    extra_files: Option<&BTreeMap<String, String>>,
) -> BTreeSet<String> {
    let mut sources: BTreeMap<String, String> = BTreeMap::new();

    if let Some((root, source)) = repo_root {
        sources.extend(load_source_tree_rs_files(
            root,
            source,
            "server-rs/crates/af-desk-server/tests",
            false,
        ));
        for prefix in DESK_SERVER_SRC_PREFIXES {
            sources.extend(load_source_tree_rs_files(
                root,
                source,
                prefix.trim_end_matches('/'),
                true,
            ));
        }
    }

    if let Some(extra) = extra_files {
        for (path, content) in extra {
            let norm = normalize_path(path);
            if is_desk_server_test(&norm) || is_desk_server_src(&norm) {
                sources.insert(norm, content.clone());
            }
        }
    }

    for (path, maybe_content) in diff_overlay {
        if !(is_desk_server_test(path) || is_desk_server_src(path)) {
            continue;
        }
        match maybe_content {
            Some(content) => {
                sources.insert(path.clone(), content.clone());
            }
            None => {
                sources.remove(path);
            }
        }
    }

    let mut tested_codes = BTreeSet::new();
    for (path, content) in &sources {
        if is_desk_server_test(path) {
            let lexed = lex_source(Language::Rust, content);
            let assert_ranges = collect_assert_macro_ranges(&lexed.code_no_strings);
            collect_asserted_literals(&lexed, &assert_ranges, None, &mut tested_codes);
        } else if is_desk_server_src(path) && content.contains("test") {
            let lexed = lex_source(Language::Rust, content);
            if !lexed.test_ranges.is_empty() {
                let assert_ranges = collect_assert_macro_ranges(&lexed.code_no_strings);
                collect_asserted_literals(
                    &lexed,
                    &assert_ranges,
                    Some(&lexed.test_ranges),
                    &mut tested_codes,
                );
            }
        }
    }

    tested_codes
}

fn collect_assert_macro_ranges(code_no_strings: &str) -> Vec<ByteRange> {
    let bytes = code_no_strings.as_bytes();
    let mut ranges = Vec::new();
    for name in ASSERT_MACROS {
        let nbytes = name.as_bytes();
        let mut i = 0usize;
        while i + nbytes.len() < bytes.len() {
            if &bytes[i..i + nbytes.len()] == nbytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + nbytes.len())
            {
                let mut j = i + nbytes.len();
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'!') {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if let Some(&open_ch) = bytes.get(j) {
                        let close_ch = match open_ch {
                            b'(' => Some(b')'),
                            b'[' => Some(b']'),
                            b'{' => Some(b'}'),
                            _ => None,
                        };
                        if let Some(close_ch) = close_ch
                            && let Some(end_pos) = find_matching_delim(bytes, j, open_ch, close_ch)
                        {
                            ranges.push(ByteRange {
                                start: j + 1,
                                end: end_pos,
                            });
                            i = j + 1;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
    }
    ranges
}

fn collect_asserted_literals(
    lexed: &LexedFile,
    assert_ranges: &[ByteRange],
    required_test_ranges: Option<&[ByteRange]>,
    out: &mut BTreeSet<String>,
) {
    if assert_ranges.is_empty() {
        return;
    }
    for lit in &lexed.strings {
        if lit.value.is_empty() {
            continue;
        }
        let in_assert = assert_ranges
            .iter()
            .any(|r| lit.start_byte >= r.start && lit.end_byte <= r.end);
        if !in_assert {
            continue;
        }
        if let Some(test_ranges) = required_test_ranges {
            let in_test = test_ranges
                .iter()
                .any(|r| lit.start_byte >= r.start && lit.end_byte <= r.end);
            if !in_test {
                continue;
            }
        }
        out.insert(lit.value.clone());
    }
}
