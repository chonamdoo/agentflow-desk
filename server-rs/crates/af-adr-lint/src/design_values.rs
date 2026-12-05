use std::collections::{BTreeMap, BTreeSet};

use crate::Violation;
use crate::lexer::{ByteRange, LexedFile};
use crate::rules::{has_hardcoded_color, is_test_path};
use crate::text::is_word_start;

pub const RULE_ID: &str = "gpui-direct-design-value";

const GPUI_SRC_PREFIX: &str = "experiments/desk-gpui/crates/desk-gpui/src/";
const SSOT_FILES: [&str; 2] = ["theme.rs", "ui_components.rs"];
const EXEMPT_DIRS: [&str; 2] = ["ui_components/", "gallery/"];
const DESIGN_TOKENS_FILE: &str = "design_tokens.rs";
const DIM_MODULE: &str = "dim";

const DESIGN_ARG_CALLS: [&str; 7] = [
    "px",
    "rems",
    "text_size",
    "line_height",
    "opacity",
    "size",
    "point",
];
const RATIO_CALL: &str = "relative";
const RGBA_RETURN_TYPE: &str = "-> Rgba";

const BOX_PREFIXES: [&str; 29] = [
    "p", "pt", "pb", "px", "py", "pl", "pr", "m", "mt", "mb", "mx", "my", "ml", "mr", "inset",
    "top", "bottom", "left", "right", "w", "h", "size", "min_w", "min_h", "max_w", "max_h", "gap",
    "gap_x", "gap_y",
];
const CORNER_PREFIXES: [&str; 9] = [
    "rounded",
    "rounded_t",
    "rounded_b",
    "rounded_r",
    "rounded_l",
    "rounded_tl",
    "rounded_tr",
    "rounded_bl",
    "rounded_br",
];
const CORNER_VALUE_SUFFIXES: [&str; 7] = ["xs", "sm", "md", "lg", "xl", "2xl", "3xl"];
const BORDER_PREFIXES: [&str; 7] = [
    "border", "border_t", "border_b", "border_r", "border_l", "border_x", "border_y",
];
const TEXT_SIZE_HELPERS: [&str; 7] = [
    "text_xs",
    "text_sm",
    "text_base",
    "text_lg",
    "text_xl",
    "text_2xl",
    "text_3xl",
];
const NUMERIC_SUFFIXES: [&str; 12] = [
    "f32", "f64", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];

struct Finding {
    line: usize,
    trigger_lines: [usize; 2],
    message: String,
}

enum Frame {
    Design(&'static str),
    Ratio,
    Other,
}

pub fn is_direct_design_value_target(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(GPUI_SRC_PREFIX) else {
        return false;
    };
    if is_test_path(path) || !path.ends_with(".rs") {
        return false;
    }
    !(SSOT_FILES.contains(&rest) || EXEMPT_DIRS.iter().any(|dir| rest.starts_with(dir)))
}

pub fn check_gpui_direct_design_values(
    path: &str,
    lexed: &LexedFile,
    lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if lines.is_empty() || !is_direct_design_value_target(path) {
        return;
    }
    let mut exempt = lexed.test_ranges.clone();
    if path.strip_prefix(GPUI_SRC_PREFIX) == Some(DESIGN_TOKENS_FILE) {
        exempt.extend(module_body_range(&lexed.code_no_strings, DIM_MODULE));
    }
    let scan = Scan { lexed, exempt };

    let mut findings = Vec::new();
    scan.collect_design_arg_values(&mut findings);
    scan.collect_raw_colors(lines, &mut findings);
    scan.collect_value_helpers(&mut findings);

    for finding in findings {
        if finding.trigger_lines.iter().any(|l| lines.contains(l)) {
            violations.push(Violation {
                path: path.to_string(),
                line: finding.line,
                rule: RULE_ID,
                message: finding.message,
            });
        }
    }
}

struct Scan<'a> {
    lexed: &'a LexedFile,
    exempt: Vec<ByteRange>,
}

impl Scan<'_> {
    fn is_exempt(&self, offset: usize) -> bool {
        self.exempt.iter().any(|r| r.contains_offset(offset))
    }

    fn line(&self, offset: usize) -> usize {
        self.lexed.line_of_offset(offset)
    }

    fn collect_design_arg_values(&self, findings: &mut Vec<Finding>) {
        let code = self.lexed.code_no_strings.as_str();
        let bytes = code.as_bytes();
        let literal_consts = self.literal_initialized_consts(code);
        let mut stack: Vec<(Frame, usize)> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'(' {
                stack.push((classify_call(code, i), i));
                i += 1;
                continue;
            }
            if b == b')' {
                stack.pop();
                i += 1;
                continue;
            }
            if b.is_ascii_digit() && is_word_start(bytes, i) {
                let end = numeric_literal_end(bytes, i);
                if !is_tuple_field(bytes, i)
                    && !is_zero_literal(&code[i..end])
                    && !self.is_exempt(i)
                    && let Some((call, open)) = enclosing_design_call(&stack)
                {
                    findings.push(Finding {
                        line: self.line(i),
                        trigger_lines: [self.line(i), self.line(open)],
                        message: format!(
                            "P1 numeric literal `{}` inside `{call}(...)`; use a theme.rs scale or design_tokens.rs token",
                            &code[i..end]
                        ),
                    });
                }
                i = end;
                continue;
            }
            if is_ident_start(b) && is_word_start(bytes, i) {
                let end = ident_end(bytes, i);
                let name = &code[i..end];
                if let Some(&def_offset) = literal_consts.get(name)
                    && !self.is_exempt(i)
                    && let Some((call, _)) = enclosing_design_call(&stack)
                {
                    findings.push(Finding {
                        line: self.line(i),
                        trigger_lines: [self.line(i), self.line(def_offset)],
                        message: format!(
                            "P2 local constant `{name}` holds a numeric literal and is used inside `{call}(...)`; move the value to theme.rs or design_tokens.rs"
                        ),
                    });
                }
                i = end;
                continue;
            }
            i += 1;
        }
    }

    fn literal_initialized_consts<'c>(&self, code: &'c str) -> BTreeMap<&'c str, usize> {
        let bytes = code.as_bytes();
        let mut consts = BTreeMap::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
                i += 1;
                continue;
            }
            let end = ident_end(bytes, i);
            let keyword = &code[i..end];
            if (keyword == "const" || keyword == "static")
                && !self.is_exempt(i)
                && let Some((name, init)) = const_name_and_initializer(code, end)
                && contains_nonzero_literal(init)
            {
                consts.insert(name, i);
            }
            i = end;
        }
        consts
    }

    fn collect_raw_colors(&self, lines: &BTreeSet<usize>, findings: &mut Vec<Finding>) {
        for &line_no in lines {
            let Some(offset) = self.lexed.line_start_offset(line_no) else {
                continue;
            };
            if self.is_exempt(offset) {
                continue;
            }
            let Some(view) = self.lexed.line_view(line_no) else {
                continue;
            };
            let code = view.code_no_strings.replace(RGBA_RETURN_TYPE, "");
            if has_hardcoded_color(&code, &code, true) {
                findings.push(Finding {
                    line: line_no,
                    trigger_lines: [line_no, line_no],
                    message: "P3 raw color literal; use a ThemePalette color from theme.rs"
                        .to_string(),
                });
            }
        }
    }

    fn collect_value_helpers(&self, findings: &mut Vec<Finding>) {
        let code = self.lexed.code_no_strings.as_str();
        let bytes = code.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
                i += 1;
                continue;
            }
            let end = ident_end(bytes, i);
            let name = &code[i..end];
            let is_method_call =
                i > 0 && bytes[i - 1] == b'.' && code[end..].trim_start().starts_with('(');
            if is_method_call && is_value_helper(name) && !self.is_exempt(i) {
                findings.push(Finding {
                    line: self.line(i),
                    trigger_lines: [self.line(i), self.line(i)],
                    message: format!(
                        "P4 gpui helper `.{name}()` carries its value in the name; use a theme.rs scale or design_tokens.rs token"
                    ),
                });
            }
            i = end;
        }
    }
}

fn classify_call(code: &str, open: usize) -> Frame {
    let bytes = code.as_bytes();
    let before = code[..open].trim_end();
    let end = before.len();
    if end == 0 || !is_ident_byte(bytes[end - 1]) {
        return Frame::Other;
    }
    let mut start = end;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    if !is_word_start(bytes, start) {
        return Frame::Other;
    }
    let name = &code[start..end];
    let preceded_by_fn = code[..start]
        .trim_end()
        .strip_suffix("fn")
        .is_some_and(|rest| rest.bytes().last().is_none_or(|b| !is_ident_byte(b)));
    if preceded_by_fn {
        return Frame::Other;
    }
    if name == RATIO_CALL {
        return Frame::Ratio;
    }
    match DESIGN_ARG_CALLS.iter().find(|call| **call == name) {
        Some(call) => Frame::Design(call),
        None => Frame::Other,
    }
}

fn enclosing_design_call(stack: &[(Frame, usize)]) -> Option<(&'static str, usize)> {
    for (frame, open) in stack.iter().rev() {
        match frame {
            Frame::Ratio => return None,
            Frame::Design(call) => return Some((*call, *open)),
            Frame::Other => {}
        }
    }
    None
}

fn const_name_and_initializer(code: &str, after_keyword: usize) -> Option<(&str, &str)> {
    let bytes = code.as_bytes();
    let mut pos = skip_whitespace(bytes, after_keyword);
    let mut name_end = ident_end(bytes, pos);
    if name_end == pos {
        return None;
    }
    let mut name = &code[pos..name_end];
    if name == "fn" {
        return None;
    }
    if name == "mut" {
        pos = skip_whitespace(bytes, name_end);
        name_end = ident_end(bytes, pos);
        if name_end == pos {
            return None;
        }
        name = &code[pos..name_end];
    }
    let colon = skip_whitespace(bytes, name_end);
    if bytes.get(colon) != Some(&b':') {
        return None;
    }
    let eq = find_at_depth_zero(bytes, colon + 1, b'=')?;
    let semi = find_at_depth_zero(bytes, eq + 1, b';')?;
    Some((name, &code[eq + 1..semi]))
}

fn find_at_depth_zero(bytes: &[u8], from: usize, target: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        if depth == 0 && b == target {
            return Some(i);
        }
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn contains_nonzero_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && is_word_start(bytes, i) {
            let end = numeric_literal_end(bytes, i);
            if !is_tuple_field(bytes, i) && !is_zero_literal(&text[i..end]) {
                return true;
            }
            i = end;
            continue;
        }
        if is_ident_start(bytes[i]) {
            i = ident_end(bytes, i);
            continue;
        }
        i += 1;
    }
    false
}

fn module_body_range(code: &str, module: &str) -> Option<ByteRange> {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
            i += 1;
            continue;
        }
        let end = ident_end(bytes, i);
        if &code[i..end] == "mod" {
            let name_start = skip_whitespace(bytes, end);
            let name_end = ident_end(bytes, name_start);
            let brace = skip_whitespace(bytes, name_end);
            if &code[name_start..name_end] == module && bytes.get(brace) == Some(&b'{') {
                let close = matching_brace(bytes, brace)?;
                return Some(ByteRange {
                    start: brace,
                    end: close + 1,
                });
            }
        }
        i = end;
    }
    None
}

fn matching_brace(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_value_helper(name: &str) -> bool {
    if TEXT_SIZE_HELPERS.contains(&name) {
        return true;
    }
    let suffixes_after = |prefixes: &[&str]| -> Vec<&str> {
        prefixes
            .iter()
            .filter_map(|prefix| name.strip_prefix(prefix)?.strip_prefix('_'))
            .collect()
    };
    if suffixes_after(&CORNER_PREFIXES)
        .iter()
        .any(|s| CORNER_VALUE_SUFFIXES.contains(s))
    {
        return true;
    }
    if suffixes_after(&BORDER_PREFIXES)
        .iter()
        .any(|s| is_border_width_value(s))
    {
        return true;
    }
    suffixes_after(&BOX_PREFIXES).iter().any(|s| {
        let length = s.strip_prefix("neg_").unwrap_or(s);
        is_box_length_value(length)
    })
}

fn is_box_length_value(suffix: &str) -> bool {
    if suffix == "px" {
        return true;
    }
    let whole = suffix.strip_suffix("p5").unwrap_or(suffix);
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && (suffix != whole || whole.bytes().any(|b| b != b'0'))
}

fn is_border_width_value(suffix: &str) -> bool {
    !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && suffix.parse::<u32>().is_ok_and(|width| width >= 2)
}

fn numeric_literal_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if is_ident_byte(b) {
            i += 1;
            continue;
        }
        if b == b'.' {
            let next = bytes.get(i + 1).copied();
            let continues_number = next.is_some_and(|n| n.is_ascii_digit());
            let bare_trailing_dot = !next.is_some_and(|n| n == b'.' || is_ident_start(n));
            if continues_number || bare_trailing_dot {
                i += 1;
                continue;
            }
        }
        break;
    }
    i
}

fn is_tuple_field(bytes: &[u8], start: usize) -> bool {
    start >= 2
        && bytes[start - 1] == b'.'
        && (is_ident_byte(bytes[start - 2]) || matches!(bytes[start - 2], b')' | b']'))
}

fn is_zero_literal(literal: &str) -> bool {
    let compact: String = literal.chars().filter(|c| *c != '_').collect();
    let lower = compact.to_ascii_lowercase();
    if let Some(digits) = ["0x", "0o", "0b"]
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
    {
        let digits = NUMERIC_SUFFIXES
            .iter()
            .find_map(|suffix| digits.strip_suffix(suffix))
            .unwrap_or(digits);
        return digits.bytes().all(|b| b == b'0');
    }
    let unsuffixed = NUMERIC_SUFFIXES
        .iter()
        .find_map(|suffix| lower.strip_suffix(suffix))
        .unwrap_or(&lower);
    let mantissa = unsuffixed.split('e').next().unwrap_or(unsuffixed);
    mantissa.bytes().all(|b| b == b'0' || b == b'.')
}

fn skip_whitespace(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn ident_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_ident_byte(bytes[end]) {
        end += 1;
    }
    end
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
