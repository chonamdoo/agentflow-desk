use std::collections::BTreeSet;

use crate::Violation;
use crate::lexer::{Language, LexedFile};
use crate::rules::is_test_path;
use crate::text::{is_word_end, is_word_start};

pub const WEB_SPACING_RULE_ID: &str = "web-direct-spacing-value";
pub const ANDROID_SPACING_RULE_ID: &str = "android-direct-spacing-value";
pub const IOS_SPACING_RULE_ID: &str = "ios-direct-spacing-value";

const WEB_SRC_PREFIX: &str = "app/apps/web/src/";
const WEB_GENERATED_PREFIX: &str = "app/apps/web/src/generated/";
const ANDROID_PREFIX: &str = "mobile/android/";
const IOS_PREFIX: &str = "mobile/ios/";

const ANDROID_SSOT_FILES: [&str; 2] = [
    "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt",
    "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt",
];

const IOS_SSOT_FILES: [&str; 2] = [
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift",
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift",
];

const WEB_TAILWIND_SPACING_PREFIXES: [&str; 41] = [
    "p",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "ps",
    "pe",
    "m",
    "mx",
    "my",
    "mt",
    "mr",
    "mb",
    "ml",
    "ms",
    "me",
    "gap",
    "gap-x",
    "gap-y",
    "space-x",
    "space-y",
    "scroll-p",
    "scroll-px",
    "scroll-py",
    "scroll-pt",
    "scroll-pr",
    "scroll-pb",
    "scroll-pl",
    "scroll-ps",
    "scroll-pe",
    "scroll-m",
    "scroll-mx",
    "scroll-my",
    "scroll-mt",
    "scroll-mr",
    "scroll-mb",
    "scroll-ml",
    "scroll-ms",
    "scroll-me",
];

const WEB_INLINE_SPACING_PROPS: [&str; 39] = [
    "padding",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "paddingLeft",
    "paddingInline",
    "paddingInlineStart",
    "paddingInlineEnd",
    "paddingBlock",
    "paddingBlockStart",
    "paddingBlockEnd",
    "margin",
    "marginTop",
    "marginRight",
    "marginBottom",
    "marginLeft",
    "marginInline",
    "marginInlineStart",
    "marginInlineEnd",
    "marginBlock",
    "marginBlockStart",
    "marginBlockEnd",
    "gap",
    "rowGap",
    "columnGap",
    "scrollPadding",
    "scrollPaddingTop",
    "scrollPaddingRight",
    "scrollPaddingBottom",
    "scrollPaddingLeft",
    "scrollPaddingInline",
    "scrollPaddingBlock",
    "scrollMargin",
    "scrollMarginTop",
    "scrollMarginRight",
    "scrollMarginBottom",
    "scrollMarginLeft",
    "scrollMarginInline",
    "scrollMarginBlock",
];

const ANDROID_SPACING_CALLS: [&str; 4] =
    ["padding", "absolutePadding", "PaddingValues", "spacedBy"];
const ANDROID_NAMED_SPACING_ARGS: [&str; 5] = [
    "spacing",
    "horizontalSpacing",
    "verticalSpacing",
    "itemSpacing",
    "contentPadding",
];
const ANDROID_SPACER_SIZING_CALLS: [&str; 3] = ["height", "width", "size"];

const IOS_METHOD_SPACING_CALLS: [&str; 2] = ["padding", "contentMargins"];
const IOS_LABELED_SPACING_ARGS: [&str; 3] = ["spacing", "horizontalSpacing", "verticalSpacing"];

pub fn check_web_direct_spacing_values(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !matches!(lexed.language, Language::TsJs { .. })
        || !path.starts_with(WEB_SRC_PREFIX)
        || path.starts_with(WEB_GENERATED_PREFIX)
        || is_test_path(path)
        || added_lines.is_empty()
    {
        return;
    }

    let mut reported_lines = BTreeSet::new();

    for lit in &lexed.strings {
        if lit.end_line < *added_lines.first().unwrap_or(&usize::MAX) {
            continue;
        }
        let mut line_no = lit.start_line;
        for raw_line in lit.value.split('\n') {
            if added_lines.contains(&line_no)
                && !lexed.is_line_in_test(line_no)
                && !reported_lines.contains(&line_no)
                && let Some(token) = find_forbidden_tailwind_spacing_token(raw_line)
            {
                reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: WEB_SPACING_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "direct arbitrary spacing class {token:?} is forbidden; use --s*u spacing tokens"
                    ),
                });
            }
            line_no += 1;
        }
    }

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if let Some((prop, value)) =
            find_forbidden_inline_spacing_prop(&view.code_only, &view.code_no_strings)
        {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: WEB_SPACING_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "direct static inline spacing {prop}: {value} is forbidden; use var(--s*u)"
                ),
            });
        }
    }
}

pub fn check_android_direct_spacing_values(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !matches!(lexed.language, Language::Kotlin)
        || !path.starts_with(ANDROID_PREFIX)
        || is_test_path(path)
        || ANDROID_SSOT_FILES.contains(&path)
        || added_lines.is_empty()
    {
        return;
    }

    let code = &lexed.code_no_strings;
    let mut reported_lines = BTreeSet::new();

    for call in ANDROID_SPACING_CALLS {
        for open_paren in find_call_open_parens(code, call, false) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            for (rel_off, lit_text) in find_nonzero_dp_literals(args_slice) {
                let abs_off = open_paren + 1 + rel_off;
                let line_no = lexed.line_of_offset(abs_off);
                if !added_lines.contains(&line_no)
                    || lexed.is_line_in_test(line_no)
                    || reported_lines.contains(&line_no)
                {
                    continue;
                }
                if is_in_android_window_insets_context(args_slice, rel_off) {
                    continue;
                }
                reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: ANDROID_SPACING_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "direct spacing literal {lit_text} in {call}(...) is forbidden; use AgentFlowSpacing.*"
                    ),
                });
            }
        }
    }

    for open_paren in find_call_open_parens(code, "Spacer", false) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let spacer_args = &code[open_paren + 1..close_paren];
        for size_call in ANDROID_SPACER_SIZING_CALLS {
            for rel_open in find_call_open_parens(spacer_args, size_call, false) {
                let Some(rel_close) = find_matching_paren(spacer_args, rel_open) else {
                    continue;
                };
                let inner = &spacer_args[rel_open + 1..rel_close];
                for (inner_off, lit_text) in find_nonzero_dp_literals(inner) {
                    let abs_off = open_paren + 1 + rel_open + 1 + inner_off;
                    let line_no = lexed.line_of_offset(abs_off);
                    if !added_lines.contains(&line_no)
                        || lexed.is_line_in_test(line_no)
                        || reported_lines.contains(&line_no)
                    {
                        continue;
                    }
                    if is_in_android_window_insets_context(spacer_args, rel_open + 1 + inner_off) {
                        continue;
                    }
                    reported_lines.insert(line_no);
                    violations.push(Violation {
                        rule: ANDROID_SPACING_RULE_ID,
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "direct spacing literal {lit_text} in Spacer({size_call}(...)) is forbidden; use AgentFlowSpacing.*"
                        ),
                    });
                }
            }
        }
    }

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if view.code_no_strings.contains("WindowInsets") {
            continue;
        }
        if let Some((arg_name, lit_text)) = find_android_named_spacing_dp(&view.code_no_strings) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: ANDROID_SPACING_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "direct spacing literal {arg_name} = {lit_text} is forbidden; use AgentFlowSpacing.*"
                ),
            });
        }
    }
}

struct IosScanCtx<'a> {
    path: &'a str,
    lexed: &'a LexedFile,
    added_lines: &'a BTreeSet<usize>,
    reported_lines: BTreeSet<usize>,
}

pub fn check_ios_direct_spacing_values(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !matches!(lexed.language, Language::Swift)
        || !path.starts_with(IOS_PREFIX)
        || is_test_path(path)
        || IOS_SSOT_FILES.contains(&path)
        || added_lines.is_empty()
    {
        return;
    }

    let code = &lexed.code_no_strings;
    let mut ctx = IosScanCtx {
        path,
        lexed,
        added_lines,
        reported_lines: BTreeSet::new(),
    };

    for method in IOS_METHOD_SPACING_CALLS {
        for open_paren in find_call_open_parens(code, method, true) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            check_ios_spacing_args(&mut ctx, open_paren + 1, args_slice, method, violations);
        }
    }

    for open_paren in find_call_open_parens(code, "EdgeInsets", false) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        check_ios_spacing_args(
            &mut ctx,
            open_paren + 1,
            args_slice,
            "EdgeInsets",
            violations,
        );
    }

    for label in IOS_LABELED_SPACING_ARGS {
        for (colon_off, rhs_start, rhs_end) in find_swift_labeled_args(code, label) {
            if is_enclosing_call_safe_area_inset(code, colon_off) {
                continue;
            }
            let rhs = &code[rhs_start..rhs_end];
            if is_ios_dynamic_geometry_expr(rhs) {
                continue;
            }
            if let Some((rel_off, lit_text)) = extract_swift_direct_nonzero_number(rhs) {
                let abs_off = rhs_start + rel_off;
                let line_no = ctx.lexed.line_of_offset(abs_off);
                if !ctx.added_lines.contains(&line_no)
                    || ctx.lexed.is_line_in_test(line_no)
                    || ctx.reported_lines.contains(&line_no)
                {
                    continue;
                }
                ctx.reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: IOS_SPACING_RULE_ID,
                    path: ctx.path.to_string(),
                    line: line_no,
                    message: format!(
                        "direct spacing literal {label}: {lit_text} is forbidden; use AgentFlowSpace.*"
                    ),
                });
            }
        }
    }
}

fn check_ios_spacing_args(
    ctx: &mut IosScanCtx<'_>,
    base_offset: usize,
    args_slice: &str,
    call_name: &str,
    violations: &mut Vec<Violation>,
) {
    for (seg_start, seg) in split_top_level_args(args_slice) {
        if is_ios_dynamic_geometry_expr(seg) {
            continue;
        }
        let expr_slice = strip_swift_arg_label(seg);
        let expr_rel = expr_slice.as_ptr() as usize - seg.as_ptr() as usize;
        if let Some((lit_rel, lit_text)) = extract_swift_direct_nonzero_number(expr_slice) {
            let abs_off = base_offset + seg_start + expr_rel + lit_rel;
            let line_no = ctx.lexed.line_of_offset(abs_off);
            if !ctx.added_lines.contains(&line_no)
                || ctx.lexed.is_line_in_test(line_no)
                || ctx.reported_lines.contains(&line_no)
            {
                continue;
            }
            ctx.reported_lines.insert(line_no);
            violations.push(Violation {
                rule: IOS_SPACING_RULE_ID,
                path: ctx.path.to_string(),
                line: line_no,
                message: format!(
                    "direct spacing literal {lit_text} in {call_name}(...) is forbidden; use AgentFlowSpace.*"
                ),
            });
        }
    }
}

fn find_forbidden_tailwind_spacing_token(text: &str) -> Option<String> {
    for raw_token in text.split_whitespace() {
        let token = raw_token.trim_matches(|c: char| matches!(c, ',' | ';' | '"' | '\'' | '`'));
        if token.is_empty() {
            continue;
        }
        let base = strip_tailwind_variants(token);
        let base = base.trim_start_matches('!').trim_end_matches('!');
        let base = base.strip_prefix('-').unwrap_or(base);
        let Some((prefix, rest)) = base.split_once("-[") else {
            continue;
        };
        let Some(inner) = rest.strip_suffix(']') else {
            continue;
        };
        if !WEB_TAILWIND_SPACING_PREFIXES.contains(&prefix) {
            continue;
        }
        let inner = inner.strip_prefix("length:").unwrap_or(inner);
        if is_forbidden_web_css_spacing_expr(inner, true) {
            return Some(token.to_string());
        }
    }
    None
}

fn strip_tailwind_variants(token: &str) -> &str {
    let bytes = token.as_bytes();
    let mut bracket_depth = 0usize;
    let mut last_colon = None;
    for (idx, &b) in bytes.iter().enumerate() {
        match b {
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b':' if bracket_depth == 0 => last_colon = Some(idx),
            _ => {}
        }
    }
    match last_colon {
        Some(pos) => &token[pos + 1..],
        None => token,
    }
}

fn is_forbidden_web_css_spacing_expr(expr: &str, allow_bare_number: bool) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("safe-area") {
        return false;
    }
    let stripped = strip_css_var_calls(&lower);
    let stripped = stripped.trim();
    if stripped.is_empty() {
        return false;
    }
    if contains_nonzero_css_length_literal(stripped) {
        return true;
    }
    if allow_bare_number && is_nonzero_number_literal(stripped) {
        return true;
    }
    false
}

fn strip_css_var_calls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if input[i..].starts_with("var(") && is_word_start(bytes, i) {
            let mut depth = 0usize;
            let mut j = i + 3;
            while j < bytes.len() {
                match bytes[j] {
                    b'(' => depth += 1,
                    b')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            out.push(' ');
            i = j;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn contains_nonzero_css_length_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let start_num = bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit());
        if start_num && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            let mut seen_dot = false;
            while i < bytes.len() {
                if bytes[i].is_ascii_digit() {
                    i += 1;
                } else if bytes[i] == b'.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let num_str = &text[start..i];
            let unit_start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'%') {
                i += 1;
            }
            let unit = &text[unit_start..i];
            let is_length_unit = matches!(
                unit,
                "px" | "rem"
                    | "em"
                    | "pt"
                    | "ch"
                    | "ex"
                    | "vw"
                    | "vh"
                    | "vmin"
                    | "vmax"
                    | "dvh"
                    | "dvw"
                    | "svh"
                    | "svw"
                    | "lvh"
                    | "lvw"
                    | "cm"
                    | "mm"
                    | "in"
                    | "%"
            );
            if is_length_unit && is_nonzero_number_literal(num_str) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn is_nonzero_number_literal(raw: &str) -> bool {
    let trimmed = raw.trim().trim_start_matches(['+', '-']);
    if trimmed.is_empty() {
        return false;
    }
    let clean = trimmed
        .trim_end_matches(['f', 'F', 'd', 'D'])
        .replace('_', "");
    if clean.is_empty() {
        return false;
    }
    match clean.parse::<f64>() {
        Ok(val) => val.is_finite() && val != 0.0,
        Err(_) => false,
    }
}

fn find_forbidden_inline_spacing_prop(
    code_only: &str,
    code_no_strings: &str,
) -> Option<(&'static str, String)> {
    let bytes = code_no_strings.as_bytes();
    for prop in WEB_INLINE_SPACING_PROPS {
        let pbytes = prop.as_bytes();
        let mut i = 0usize;
        while i + pbytes.len() <= bytes.len() {
            if &bytes[i..i + pbytes.len()] == pbytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + pbytes.len())
            {
                let mut before = i;
                while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                    before -= 1;
                }
                let preceded_by_dot_or_q = before > 0 && matches!(bytes[before - 1], b'.' | b'?');
                if !preceded_by_dot_or_q {
                    let mut after = i + pbytes.len();
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    if after < bytes.len()
                        && bytes[after] == b':'
                        && bytes.get(after + 1) != Some(&b':')
                    {
                        let rhs_raw = extract_inline_prop_rhs(&code_only[after + 1..]);
                        if let Some(bad) = check_inline_spacing_rhs(rhs_raw) {
                            return Some((prop, bad));
                        }
                    }
                }
            }
            i += 1;
        }
    }
    None
}

fn extract_inline_prop_rhs(rest: &str) -> &str {
    let trimmed = rest.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    let mut paren_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b',' | b'}' | b';' if paren_depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    trimmed[..i].trim()
}

fn check_inline_spacing_rhs(rhs: &str) -> Option<String> {
    if rhs.is_empty() {
        return None;
    }
    if is_nonzero_number_literal(rhs) {
        return Some(rhs.to_string());
    }
    let bytes = rhs.as_bytes();
    if bytes.len() >= 2
        && matches!(bytes[0], b'"' | b'\'' | b'`')
        && bytes[0] == bytes[bytes.len() - 1]
    {
        let inner = &rhs[1..rhs.len() - 1];
        if bytes[0] == b'`' && inner.contains("${") {
            return None;
        }
        if is_forbidden_web_css_spacing_expr(inner, true) {
            return Some(rhs.to_string());
        }
    }
    None
}

fn find_call_open_parens(code: &str, name: &str, require_leading_dot: bool) -> Vec<usize> {
    let h = code.as_bytes();
    let w = name.as_bytes();
    let mut out = Vec::new();
    if w.is_empty() || h.len() < w.len() + 1 {
        return out;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let mut before = i;
            while before > 0 && h[before - 1].is_ascii_whitespace() {
                before -= 1;
            }
            let has_dot = before > 0 && h[before - 1] == b'.';
            let is_decl = is_preceded_by_fn_keyword(code, before);
            if (!require_leading_dot || has_dot) && !is_decl {
                let mut after = i + w.len();
                while after < h.len() && h[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < h.len() && h[after] == b'(' {
                    out.push(after);
                }
            }
        }
        i += 1;
    }
    out
}

fn is_preceded_by_fn_keyword(code: &str, end: usize) -> bool {
    let prefix = code[..end].trim_end();
    for kw in ["fun", "func", "fn"] {
        if let Some(before_kw) = prefix.strip_suffix(kw)
            && before_kw
                .bytes()
                .next_back()
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
        {
            return true;
        }
    }
    false
}

fn find_matching_paren(code: &str, open_paren: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut i = open_paren;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_nonzero_dp_literals(text: &str) -> Vec<(usize, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 3] == b".dp" && is_word_end(bytes, i + 3) {
            let mut num_end = i;
            let mut paren_wrapped = false;
            if num_end > 0 && bytes[num_end - 1] == b')' {
                num_end -= 1;
                paren_wrapped = true;
            }
            let mut num_start = num_end;
            while num_start > 0
                && (bytes[num_start - 1].is_ascii_digit()
                    || matches!(bytes[num_start - 1], b'.' | b'_' | b'f' | b'F'))
            {
                num_start -= 1;
            }
            if paren_wrapped
                && num_start > 0
                && matches!(bytes[num_start - 1], b'-' | b'+')
                && num_start >= 2
                && bytes[num_start - 2] == b'('
            {
                num_start -= 1;
            }
            let prev_ok = num_start == 0
                || !(bytes[num_start - 1].is_ascii_alphanumeric() || bytes[num_start - 1] == b'_');
            if num_start < num_end && prev_ok {
                let num_slice = &text[num_start..num_end];
                if is_nonzero_number_literal(num_slice) {
                    let report_start =
                        if paren_wrapped && num_start > 0 && bytes[num_start - 1] == b'(' {
                            num_start - 1
                        } else {
                            num_start
                        };
                    out.push((report_start, text[report_start..i + 3].to_string()));
                }
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

fn is_in_android_window_insets_context(slice: &str, offset: usize) -> bool {
    let prefix = &slice[..offset];
    if let Some(wi_pos) = prefix.rfind("WindowInsets") {
        let between = &prefix[wi_pos..];
        let opens = between.bytes().filter(|&b| b == b'(').count();
        let closes = between.bytes().filter(|&b| b == b')').count();
        if opens > closes {
            return true;
        }
    }
    false
}

fn find_android_named_spacing_dp(line: &str) -> Option<(&'static str, String)> {
    let bytes = line.as_bytes();
    for arg in ANDROID_NAMED_SPACING_ARGS {
        let abytes = arg.as_bytes();
        let mut i = 0usize;
        while i + abytes.len() <= bytes.len() {
            if &bytes[i..i + abytes.len()] == abytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + abytes.len())
            {
                let rest = line[i + abytes.len()..].trim_start();
                if let Some(after_eq) = rest.strip_prefix('=')
                    && !after_eq.starts_with('=')
                {
                    let rhs = after_eq.trim_start();
                    let end = rhs.find([',', ')', ';']).unwrap_or(rhs.len());
                    let candidate = rhs[..end].trim();
                    if let Some((_, lit)) = find_nonzero_dp_literals(candidate).into_iter().next() {
                        return Some((arg, lit));
                    }
                }
            }
            i += 1;
        }
    }
    None
}

fn split_top_level_args(args: &str) -> Vec<(usize, &str)> {
    let bytes = args.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b',' if paren == 0 && bracket == 0 && brace == 0 => {
                out.push((start, &args[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= args.len() {
        out.push((start, &args[start..]));
    }
    out
}

fn strip_swift_arg_label(seg: &str) -> &str {
    let bytes = seg.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => paren += 1,
            b')' => paren = paren.saturating_sub(1),
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => brace += 1,
            b'}' => brace = brace.saturating_sub(1),
            b':' if paren == 0 && bracket == 0 && brace == 0 => {
                let label = seg[..i].trim();
                if !label.is_empty()
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return &seg[i + 1..];
                }
            }
            _ => {}
        }
    }
    seg
}

fn is_ios_dynamic_geometry_expr(expr: &str) -> bool {
    expr.contains("safeAreaInsets")
        || expr.contains("GeometryReader")
        || expr.contains("proxy.")
        || expr.contains("geometry.")
        || expr.contains("geo.")
}

fn extract_swift_direct_nonzero_number(expr: &str) -> Option<(usize, String)> {
    let trimmed_start = expr.trim_start();
    let leading_ws = expr.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end();
    if trimmed.is_empty() {
        return None;
    }
    if is_nonzero_number_literal(trimmed) {
        return Some((leading_ws, trimmed.to_string()));
    }
    if let Some(inner_with_close) = trimmed.strip_prefix("CGFloat(")
        && let Some(inner) = inner_with_close.strip_suffix(')')
        && is_nonzero_number_literal(inner.trim())
    {
        return Some((leading_ws, trimmed.to_string()));
    }
    None
}

fn find_swift_labeled_args(code: &str, label: &str) -> Vec<(usize, usize, usize)> {
    let h = code.as_bytes();
    let w = label.as_bytes();
    let mut out = Vec::new();
    if w.is_empty() || h.len() < w.len() + 1 {
        return out;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let mut after = i + w.len();
            while after < h.len() && h[after].is_ascii_whitespace() {
                after += 1;
            }
            if after < h.len() && h[after] == b':' && h.get(after + 1) != Some(&b':') {
                let mut before = i;
                while before > 0 && h[before - 1].is_ascii_whitespace() {
                    before -= 1;
                }
                let preceded_by_var_or_let = is_swift_decl_prefix(code, before);
                if !preceded_by_var_or_let {
                    let rhs_start = after + 1;
                    let rhs_end = find_swift_arg_end(code, rhs_start);
                    out.push((after, rhs_start, rhs_end));
                }
            }
        }
        i += 1;
    }
    out
}

fn is_swift_decl_prefix(code: &str, end: usize) -> bool {
    let prefix = code[..end].trim_end();
    for kw in ["var", "let", "case"] {
        if let Some(before_kw) = prefix.strip_suffix(kw)
            && before_kw
                .bytes()
                .next_back()
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
        {
            return true;
        }
    }
    false
}

fn find_swift_arg_end(code: &str, start: usize) -> usize {
    let bytes = code.as_bytes();
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => paren += 1,
            b')' => {
                if paren == 0 {
                    break;
                }
                paren -= 1;
            }
            b'[' => bracket += 1,
            b']' => bracket = bracket.saturating_sub(1),
            b'{' => {
                if paren == 0 && bracket == 0 {
                    break;
                }
                brace += 1;
            }
            b'}' => brace = brace.saturating_sub(1),
            b',' | b'\n' if paren == 0 && bracket == 0 && brace == 0 => break,
            _ => {}
        }
        i += 1;
    }
    i
}

fn is_enclosing_call_safe_area_inset(code: &str, pos: usize) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0isize;
    let mut i = pos;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    let mut end = i;
                    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                        end -= 1;
                    }
                    let mut start = end;
                    while start > 0
                        && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                    {
                        start -= 1;
                    }
                    let call_name = &code[start..end];
                    return matches!(call_name, "safeAreaInset" | "safeAreaPadding");
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}
