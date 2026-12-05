use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::Violation;
use crate::lexer::{ByteRange, LexedFile};
use crate::rules::is_test_path;
use crate::text::is_word_start;

pub const RULE_ID: &str = "gpui-direct-design-value";

const GPUI_SRC_PREFIX: &str = "experiments/desk-gpui/crates/desk-gpui/src/";
const SSOT_FILES: [&str; 2] = ["theme.rs", "ui_components.rs"];
const EXEMPT_DIRS: [&str; 2] = ["ui_components/", "gallery/"];
const DESIGN_TOKENS_FILE: &str = "design_tokens.rs";
const DIM_MODULE: &str = "dim";

const DESIGN_ARG_CALLS: [&str; 8] = [
    "px",
    "rems",
    "Rems",
    "text_size",
    "line_height",
    "opacity",
    "size",
    "point",
];
const CONVERSION_CALL: &str = "from";
const CONVERSION_TYPE: &str = "Pixels";
const CONVERSION_LABEL: &str = "Pixels::from";
const COLOR_CALLS: [&str; 4] = ["rgb", "rgba", "hsl", "hsla"];
const COLOR_STRUCTS: [&str; 2] = ["Rgba", "Hsla"];
const RATIO_CALL: &str = "relative";
const FRAME_INDEX_METHOD: &str = "size";
const GPUI_PATH_SEGMENT: &str = "gpui";
const LOCAL_PATH_SEGMENTS: [&str; 2] = ["Self", "self"];
const UNNAMED_CONST: &str = "_";
const TYPE_POSITION_KEYWORDS: [&str; 5] = ["impl", "for", "struct", "enum", "trait"];
const ARRAY_EXPRESSION_KEYWORDS: [&str; 12] = [
    "return", "break", "in", "if", "else", "match", "while", "yield", "mut", "move", "let", "for",
];
const SMALL_INTEGER_MAX: u32 = 255;
const MATCHES_MACRO: &str = "matches!";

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
    trigger_lines: Vec<usize>,
    color_call: Option<usize>,
    message: String,
}

struct ConstDef {
    keyword: usize,
    literals: Vec<InitLiteral>,
}

#[derive(Clone, Copy)]
struct InitLiteral {
    offset: usize,
    nonzero: bool,
    operand: bool,
    small_integer: bool,
}

impl InitLiteral {
    fn counts(&self, is_color: bool) -> bool {
        if is_color {
            !(self.operand && self.small_integer)
        } else {
            self.nonzero && !self.operand
        }
    }
}

#[derive(Clone, Copy)]
enum Terminator {
    Assign,
    Colon,
    Arrow,
    Guard,
    Bar,
    In,
}

#[derive(Clone, Copy)]
enum Frame {
    Design {
        call: &'static str,
        method: bool,
        open: usize,
    },
    Color {
        call: &'static str,
        open: usize,
    },
    Ratio,
    Index,
    Array,
    Block,
    Other,
}

enum Context {
    Design {
        call: &'static str,
        method: bool,
        open: usize,
    },
    Color {
        call: &'static str,
        open: usize,
    },
    Allowed,
    Free,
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
    let is_design_tokens = path.strip_prefix(GPUI_SRC_PREFIX) == Some(DESIGN_TOKENS_FILE);
    let mut exempt = lexed.test_ranges.clone();
    if is_design_tokens {
        exempt.extend(module_body_range(&lexed.code_no_strings, DIM_MODULE));
    }
    let scan = Scan {
        lexed,
        exempt,
        is_design_tokens,
    };

    let mut findings = Vec::new();
    scan.collect_values(&mut findings);
    scan.collect_value_helpers(&mut findings);

    let mut reported_color_calls = BTreeSet::new();
    for finding in findings {
        if !finding.trigger_lines.iter().any(|l| lines.contains(l)) {
            continue;
        }
        if finding
            .color_call
            .is_none_or(|open| reported_color_calls.insert(open))
        {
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
    is_design_tokens: bool,
}

impl Scan<'_> {
    fn is_exempt(&self, offset: usize) -> bool {
        self.exempt.iter().any(|r| r.contains_offset(offset))
    }

    fn line(&self, offset: usize) -> usize {
        self.lexed.line_of_offset(offset)
    }

    fn collect_values(&self, findings: &mut Vec<Finding>) {
        let code = self.lexed.code_no_strings.as_str();
        let bytes = code.as_bytes();
        let consts = self.literal_initialized_consts(code);
        let mut stack: Vec<Frame> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            match b {
                b'(' => stack.push(classify_call(code, i)),
                b'[' => stack.push(classify_bracket(code, i)),
                b'{' => stack.push(Frame::Block),
                b')' | b']' | b'}' => {
                    stack.pop();
                }
                _ => {}
            }
            if b.is_ascii_digit() && is_word_start(bytes, i) {
                let end = numeric_literal_end(bytes, i);
                self.check_literal(code, i, end, &stack, findings);
                i = end;
                continue;
            }
            if is_ident_start(b) && is_word_start(bytes, i) {
                let end = ident_end(bytes, i);
                self.check_identifier(code, i, end, &stack, &consts, findings);
                i = end;
                continue;
            }
            i += 1;
        }
    }

    fn check_literal(
        &self,
        code: &str,
        start: usize,
        end: usize,
        stack: &[Frame],
        findings: &mut Vec<Finding>,
    ) {
        let bytes = code.as_bytes();
        let literal = &code[start..end];
        let context = context(stack);
        let is_color = matches!(context, Context::Color { .. });
        if self.is_exempt(start)
            || is_tuple_field(bytes, start)
            || is_array_length(bytes, start, stack)
            || (is_non_value_operand(bytes, start, end) && (!is_color || is_small_integer(literal)))
        {
            return;
        }
        let line = self.line(start);
        match context {
            Context::Design { call, method, open } => {
                let is_frame_index = method
                    && call == FRAME_INDEX_METHOD
                    && is_sole_argument(bytes, open, start, end);
                if is_zero_literal(literal) || is_frame_index {
                    return;
                }
                findings.push(Finding {
                    line,
                    trigger_lines: vec![line, self.line(open)],
                    color_call: None,
                    message: format!(
                        "P1 numeric literal `{literal}` inside `{call}(...)`; use a theme.rs scale or design_tokens.rs token"
                    ),
                });
            }
            Context::Color { call, open } => {
                findings.push(Finding {
                    line,
                    trigger_lines: vec![line, self.line(open)],
                    color_call: Some(open),
                    message: format!(
                        "P3 raw color literal `{literal}` inside `{call}(...)`; use a ThemePalette color from theme.rs"
                    ),
                });
            }
            Context::Allowed => {}
            Context::Free => {
                if self.is_design_tokens && !is_zero_literal(literal) {
                    findings.push(Finding {
                        line,
                        trigger_lines: vec![line],
                        color_call: None,
                        message: format!(
                            "P2 numeric literal `{literal}` in design_tokens.rs outside `mod dim`; reference a theme.rs scale"
                        ),
                    });
                }
            }
        }
    }

    fn check_identifier(
        &self,
        code: &str,
        start: usize,
        end: usize,
        stack: &[Frame],
        consts: &BTreeMap<&str, Vec<ConstDef>>,
        findings: &mut Vec<Finding>,
    ) {
        if self.is_exempt(start) {
            return;
        }
        let bytes = code.as_bytes();
        let name = &code[start..end];
        let brace = skip_whitespace(bytes, end);
        if COLOR_STRUCTS.contains(&name)
            && bytes.get(brace) == Some(&b'{')
            && !is_type_position(code, start)
            && !is_struct_pattern(code, start, brace)
        {
            let line = self.line(start);
            findings.push(Finding {
                line,
                trigger_lines: vec![line],
                color_call: None,
                message: format!(
                    "P3 raw color struct literal `{name} {{ .. }}`; use a ThemePalette color from theme.rs"
                ),
            });
            return;
        }
        let Some(defs) = consts.get(name) else {
            return;
        };
        if !is_local_reference(code, start) {
            return;
        }
        let (call, open, is_color) = match context(stack) {
            Context::Design { call, open, .. } => (call, open, false),
            Context::Color { call, open } => (call, open, true),
            _ => return,
        };
        let counted: Vec<(usize, Vec<InitLiteral>)> = defs
            .iter()
            .map(|def| {
                let literals = def
                    .literals
                    .iter()
                    .copied()
                    .filter(|literal| literal.counts(is_color))
                    .collect::<Vec<_>>();
                (def.keyword, literals)
            })
            .filter(|(_, literals)| !literals.is_empty())
            .collect();
        if counted.is_empty() {
            return;
        }
        let small_only = counted
            .iter()
            .all(|(_, literals)| literals.iter().all(|literal| literal.small_integer));
        if is_non_value_operand(bytes, start, end) && (!is_color || small_only) {
            return;
        }
        let line = self.line(start);
        let mut trigger_lines = vec![line, self.line(open)];
        for (keyword, literals) in &counted {
            trigger_lines.push(self.line(*keyword));
            trigger_lines.extend(literals.iter().map(|literal| self.line(literal.offset)));
        }
        findings.push(Finding {
            line,
            trigger_lines,
            color_call: is_color.then_some(open),
            message: format!(
                "P2 local constant `{name}` holds a numeric literal and is used inside `{call}(...)`; move the value to theme.rs or design_tokens.rs"
            ),
        });
    }

    fn literal_initialized_consts<'c>(&self, code: &'c str) -> BTreeMap<&'c str, Vec<ConstDef>> {
        let bytes = code.as_bytes();
        let mut consts: BTreeMap<&str, Vec<ConstDef>> = BTreeMap::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if !(is_ident_start(bytes[i]) && is_word_start(bytes, i)) {
                i += 1;
                continue;
            }
            let end = ident_end(bytes, i);
            let keyword = &code[i..end];
            if (keyword == "const" || keyword == "static")
                && is_item_keyword(bytes, i)
                && !self.is_exempt(i)
                && let Some((name, init)) = const_name_and_initializer(code, end)
                && name != UNNAMED_CONST
            {
                consts.entry(name).or_default().push(ConstDef {
                    keyword: i,
                    literals: initializer_literals(code, init),
                });
            }
            i = end;
        }
        consts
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
                let line = self.line(i);
                findings.push(Finding {
                    line,
                    trigger_lines: vec![line],
                    color_call: None,
                    message: format!(
                        "P4 gpui helper `.{name}()` carries its value in the name; use a theme.rs scale or design_tokens.rs token"
                    ),
                });
            }
            i = end;
        }
    }
}

fn context(stack: &[Frame]) -> Context {
    for frame in stack.iter().rev() {
        match *frame {
            Frame::Design { call, method, open } => return Context::Design { call, method, open },
            Frame::Color { call, open } => return Context::Color { call, open },
            Frame::Ratio | Frame::Index => return Context::Allowed,
            Frame::Array | Frame::Block | Frame::Other => {}
        }
    }
    Context::Free
}

fn classify_call(code: &str, open: usize) -> Frame {
    let bytes = code.as_bytes();
    let end = code[..open].trim_end().len();
    if end == 0 || !is_ident_byte(bytes[end - 1]) {
        return Frame::Other;
    }
    let start = ident_start_before(bytes, end);
    if !is_word_start(bytes, start) || is_preceded_by_keyword(code, start, "fn") {
        return Frame::Other;
    }
    let name = &code[start..end];
    let segments = path_segments_before(code, start);
    let method = start > 0 && bytes[start - 1] == b'.';
    if !method && let Some(call) = COLOR_CALLS.iter().find(|call| **call == name) {
        return Frame::Color { call, open };
    }
    if name == CONVERSION_CALL && segments.first() == Some(&CONVERSION_TYPE) {
        return Frame::Design {
            call: CONVERSION_LABEL,
            method: false,
            open,
        };
    }
    if !segments.is_empty() && !segments.contains(&GPUI_PATH_SEGMENT) {
        return Frame::Other;
    }
    if name == RATIO_CALL {
        return Frame::Ratio;
    }
    if let Some(call) = DESIGN_ARG_CALLS.iter().find(|call| **call == name) {
        return Frame::Design { call, method, open };
    }
    Frame::Other
}

fn classify_bracket(code: &str, open: usize) -> Frame {
    let bytes = code.as_bytes();
    let Some(p) = prev_non_whitespace(bytes, open) else {
        return Frame::Array;
    };
    if matches!(bytes[p], b')' | b']') {
        return Frame::Index;
    }
    if !is_ident_byte(bytes[p]) {
        return Frame::Array;
    }
    let word_start = ident_start_before(bytes, p + 1);
    let word = &code[word_start..=p];
    let is_label = word_start > 0 && bytes[word_start - 1] == b'\'';
    if is_label || ARRAY_EXPRESSION_KEYWORDS.contains(&word) {
        Frame::Array
    } else {
        Frame::Index
    }
}

fn is_struct_pattern(code: &str, name: usize, brace: usize) -> bool {
    let bytes = code.as_bytes();
    let Some(close) = matching_brace(bytes, brace) else {
        return false;
    };
    let mut unit_start = path_start(code, name);
    let mut pos = skip_whitespace(bytes, close + 1);
    loop {
        if let Some(terminator) = pattern_terminator(&bytes[pos..]) {
            return is_pattern_start(code, unit_start, terminator);
        }
        let Some(open) = enclosing_opener(code, unit_start) else {
            return false;
        };
        let next = bytes.get(pos).copied();
        if bytes[open] == b'|' {
            return next == Some(b',');
        }
        if is_matches_macro(code, open) {
            return find_at_depth_zero(bytes, open + 1, b',', b"").is_some_and(|comma| {
                comma < unit_start && !contains_word(&code[comma..unit_start], "if")
            });
        }
        let Some((group_start, closer)) = pattern_group(code, open) else {
            return false;
        };
        if next != Some(b',') && next != Some(closer) {
            return false;
        }
        let Some(group_close) = find_at_depth_zero(bytes, open + 1, closer, b"") else {
            return false;
        };
        unit_start = group_start;
        pos = skip_whitespace(bytes, group_close + 1);
    }
}

fn pattern_terminator(next: &[u8]) -> Option<Terminator> {
    if next.starts_with(b"=>") {
        Some(Terminator::Arrow)
    } else if next.starts_with(b"=") && !next.starts_with(b"==") {
        Some(Terminator::Assign)
    } else if next.starts_with(b":") {
        Some(Terminator::Colon)
    } else if next.starts_with(b"|") && !next.starts_with(b"||") {
        Some(Terminator::Bar)
    } else if starts_with_word(next, b"if") {
        Some(Terminator::Guard)
    } else if starts_with_word(next, b"in") {
        Some(Terminator::In)
    } else {
        None
    }
}

struct PatternPrefix {
    prev: Option<u8>,
    single_bar: bool,
    after_let: bool,
    after_for: bool,
}

fn pattern_prefix(code: &str, start: usize) -> PatternPrefix {
    let mut head = start;
    loop {
        let before = code[..head].trim_end();
        if let Some(rest) = before.strip_suffix('&') {
            head = rest.len();
        } else if let Some(rest) = before.strip_suffix('@') {
            head = ident_start_before(code.as_bytes(), rest.trim_end().len());
        } else if let Some(keyword) = ["mut", "ref"]
            .into_iter()
            .find(|keyword| is_preceded_by_keyword(code, head, keyword))
        {
            head = before.len() - keyword.len();
        } else if before.ends_with(']')
            && let Some(open) = enclosing_opener(code, before.len() - 1)
            && code[..open].ends_with('#')
        {
            head = open - 1;
        } else {
            break;
        }
    }
    let before = code[..head].trim_end();
    let prev = before.bytes().last();
    PatternPrefix {
        prev,
        single_bar: prev == Some(b'|') && !before.ends_with("||"),
        after_let: is_preceded_by_keyword(code, head, "let"),
        after_for: is_preceded_by_keyword(code, head, "for"),
    }
}

fn is_pattern_start(code: &str, unit_start: usize, terminator: Terminator) -> bool {
    let p = pattern_prefix(code, unit_start);
    match terminator {
        Terminator::Assign => {
            p.after_let || matches!(p.prev, Some(b';' | b'{' | b'}')) || p.single_bar
        }
        Terminator::Colon => matches!(p.prev, Some(b'(' | b',')) || p.single_bar || p.after_let,
        Terminator::Arrow | Terminator::Guard => {
            matches!(p.prev, Some(b'{' | b',' | b'}')) || p.single_bar
        }
        Terminator::Bar => {
            matches!(p.prev, Some(b'{' | b',' | b'}' | b'(' | b'['))
                || p.single_bar
                || p.after_let
                || p.after_for
        }
        Terminator::In => p.after_for,
    }
}

fn pattern_group(code: &str, open: usize) -> Option<(usize, u8)> {
    let bytes = code.as_bytes();
    match bytes[open] {
        b'(' => {
            let end = code[..open].trim_end().len();
            if end == 0 || !is_ident_byte(bytes[end - 1]) {
                return Some((open, b')'));
            }
            let start = ident_start_before(bytes, end);
            if ARRAY_EXPRESSION_KEYWORDS.contains(&&code[start..end]) {
                Some((open, b')'))
            } else if bytes[start].is_ascii_uppercase() {
                Some((path_start(code, start), b')'))
            } else {
                None
            }
        }
        b'[' => matches!(classify_bracket(code, open), Frame::Array).then_some((open, b']')),
        _ => struct_pattern_start(code, open).map(|start| (start, b'}')),
    }
}

fn struct_pattern_start(code: &str, open: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let end = code[..open].trim_end().len();
    let start = ident_start_before(bytes, end);
    if start == end || !bytes[start].is_ascii_uppercase() {
        return None;
    }
    let head = path_start(code, start);
    let p = pattern_prefix(code, head);
    let opens_pattern = matches!(p.prev, Some(b'(' | b',' | b'{' | b'}' | b':' | b'[' | b';'))
        || p.single_bar
        || p.after_let
        || p.after_for;
    opens_pattern.then_some(head)
}

fn path_start(code: &str, start: usize) -> usize {
    let mut head = start;
    while code[..head].ends_with("::") {
        head = ident_start_before(code.as_bytes(), head - 2);
    }
    head
}

fn enclosing_opener(code: &str, before: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut seen_bar = false;
    for pos in (0..before).rev() {
        match bytes[pos] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' => {
                if depth == 0 {
                    return Some(pos);
                }
                depth -= 1;
            }
            b'|' if depth == 0 && !seen_bar => {
                if is_closure_opener(code, pos) {
                    return Some(pos);
                }
                seen_bar = true;
            }
            _ => {}
        }
    }
    None
}

fn is_closure_opener(code: &str, bar: usize) -> bool {
    let bytes = code.as_bytes();
    let opens = prev_non_whitespace(bytes, bar).is_none_or(|p| {
        matches!(bytes[p], b'(' | b',' | b'=' | b'{' | b';' | b'[' | b':')
            || bytes[..=p].ends_with(b"=>")
    }) || ["move", "return"]
        .into_iter()
        .any(|keyword| is_preceded_by_keyword(code, bar, keyword));
    opens && find_at_depth_zero(bytes, bar + 1, b'|', b"=").is_some()
}

fn is_matches_macro(code: &str, open: usize) -> bool {
    code.as_bytes()[open] == b'(' && is_preceded_by_keyword(code, open, MATCHES_MACRO)
}

fn starts_with_word(next: &[u8], word: &[u8]) -> bool {
    next.starts_with(word) && next.get(word.len()).is_none_or(|&b| !is_ident_byte(b))
}

fn contains_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .any(|i| is_word_start(bytes, i) && starts_with_word(&bytes[i..], word.as_bytes()))
}

fn is_array_length(bytes: &[u8], start: usize, stack: &[Frame]) -> bool {
    matches!(stack.last(), Some(Frame::Array))
        && prev_non_whitespace(bytes, start).is_some_and(|p| bytes[p] == b';')
}

fn is_non_value_operand(bytes: &[u8], start: usize, end: usize) -> bool {
    let next = &bytes[skip_whitespace(bytes, end).min(bytes.len())..];
    let next_is_shift = next.starts_with(b"<<") || next.starts_with(b">>");
    if !next_is_shift
        && [&b"=>"[..], b"..", b"==", b"!=", b"<", b">"]
            .iter()
            .any(|op| next.starts_with(op))
    {
        return true;
    }
    let Some(p) = prev_non_whitespace(bytes, start) else {
        return false;
    };
    let before = |back: usize| p.checked_sub(back).map(|q| bytes[q]);
    match bytes[p] {
        b'<' => before(1) != Some(b'<'),
        b'>' => !matches!(before(1), Some(b'=' | b'-' | b'>')),
        b'=' => match before(1) {
            Some(b'<') => before(2) != Some(b'<'),
            Some(b'>') => before(2) != Some(b'>'),
            Some(b'=' | b'!' | b'.') => true,
            _ => false,
        },
        b'.' => before(1) == Some(b'.'),
        _ => false,
    }
}

fn is_sole_argument(bytes: &[u8], open: usize, start: usize, end: usize) -> bool {
    prev_non_whitespace(bytes, start) == Some(open)
        && bytes.get(skip_whitespace(bytes, end)) == Some(&b')')
}

fn is_local_reference(code: &str, start: usize) -> bool {
    let before = &code[..start];
    if before.ends_with("::") {
        let segments = path_segments_before(code, start);
        return segments.len() == 1 && LOCAL_PATH_SEGMENTS.contains(&segments[0]);
    }
    if before.ends_with('.') {
        return before.ends_with("..");
    }
    true
}

fn is_type_position(code: &str, start: usize) -> bool {
    let bytes = code.as_bytes();
    let mut head_end = start;
    while code[..head_end].ends_with("::") {
        head_end = ident_start_before(bytes, head_end - 2);
    }
    let head = code[..head_end].trim_end();
    if head.ends_with("->") {
        return true;
    }
    TYPE_POSITION_KEYWORDS
        .iter()
        .any(|kw| is_preceded_by_keyword(code, head.len(), kw))
}

fn path_segments_before(code: &str, start: usize) -> Vec<&str> {
    let bytes = code.as_bytes();
    let mut segments = Vec::new();
    let mut end = start;
    while code[..end].ends_with("::") {
        let seg_end = end - 2;
        let seg_start = ident_start_before(bytes, seg_end);
        if seg_start == seg_end {
            break;
        }
        segments.push(&code[seg_start..seg_end]);
        end = seg_start;
    }
    segments
}

fn is_preceded_by_keyword(code: &str, start: usize, keyword: &str) -> bool {
    code[..start]
        .trim_end()
        .strip_suffix(keyword)
        .is_some_and(|rest| rest.bytes().last().is_none_or(|b| !is_ident_byte(b)))
}

fn is_item_keyword(bytes: &[u8], start: usize) -> bool {
    let is_lifetime = start > 0 && bytes[start - 1] == b'\'';
    let in_generic_params =
        prev_non_whitespace(bytes, start).is_some_and(|p| matches!(bytes[p], b'<' | b','));
    !is_lifetime && !in_generic_params
}

fn const_name_and_initializer(code: &str, after_keyword: usize) -> Option<(&str, Range<usize>)> {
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
    if bytes.get(colon) != Some(&b':') || bytes.get(colon + 1) == Some(&b':') {
        return None;
    }
    let eq = find_at_depth_zero(bytes, colon + 1, b'=', b";{}")?;
    let semi = find_at_depth_zero(bytes, eq + 1, b';', b"}")?;
    Some((name, eq + 1..semi))
}

fn find_at_depth_zero(bytes: &[u8], from: usize, target: u8, stops: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &b) in bytes.iter().enumerate().skip(from) {
        if depth == 0 && b == target {
            return Some(offset);
        }
        if depth == 0 && stops.contains(&b) {
            return None;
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
    }
    None
}

fn initializer_literals(code: &str, init: Range<usize>) -> Vec<InitLiteral> {
    let bytes = code.as_bytes();
    let mut literals = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut i = init.start;
    while i < init.end {
        match bytes[i] {
            b'(' => stack.push(Frame::Other),
            b'[' => stack.push(classify_bracket(code, i)),
            b'{' => stack.push(Frame::Block),
            b')' | b']' | b'}' => {
                stack.pop();
            }
            _ => {}
        }
        if bytes[i].is_ascii_digit() && is_word_start(bytes, i) {
            let end = numeric_literal_end(bytes, i);
            let is_index = matches!(context(&stack), Context::Allowed);
            if !is_tuple_field(bytes, i) && !is_array_length(bytes, i, &stack) && !is_index {
                let literal = &code[i..end];
                literals.push(InitLiteral {
                    offset: i,
                    nonzero: !is_zero_literal(literal),
                    operand: is_non_value_operand(bytes, i, end),
                    small_integer: is_small_integer(literal),
                });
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
    literals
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
    let is_radix =
        bytes[start] == b'0' && matches!(bytes.get(start + 1), Some(b'x' | b'X' | b'o' | b'b'));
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
        let is_exponent_sign = matches!(b, b'+' | b'-')
            && !is_radix
            && i >= start + 2
            && matches!(bytes[i - 1], b'e' | b'E')
            && bytes[i - 2].is_ascii_digit()
            && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
        if is_exponent_sign {
            i += 1;
            continue;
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

fn is_small_integer(literal: &str) -> bool {
    let compact: String = literal.chars().filter(|c| *c != '_').collect();
    let digits = NUMERIC_SUFFIXES
        .iter()
        .filter(|suffix| !suffix.starts_with('f'))
        .find_map(|suffix| compact.strip_suffix(suffix))
        .unwrap_or(&compact);
    digits.bytes().all(|b| b.is_ascii_digit())
        && digits
            .parse::<u32>()
            .is_ok_and(|value| value <= SMALL_INTEGER_MAX)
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

fn prev_non_whitespace(bytes: &[u8], before: usize) -> Option<usize> {
    bytes[..before]
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
}

fn skip_whitespace(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn ident_start_before(bytes: &[u8], end: usize) -> usize {
    let mut start = end;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    start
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
