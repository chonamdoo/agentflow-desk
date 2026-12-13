use std::collections::{BTreeMap, BTreeSet};

use crate::Violation;
use crate::diff::FileDiff;
use crate::lexer::{Language, LexedFile};
use crate::rules::is_test_path;
use crate::text::{is_word_end, is_word_start};

pub const WEB_SPACING_RULE_ID: &str = "web-direct-spacing-value";
pub const ANDROID_SPACING_RULE_ID: &str = "android-direct-spacing-value";
pub const IOS_SPACING_RULE_ID: &str = "ios-direct-spacing-value";

const WEB_SRC_PREFIX: &str = "app/apps/web/src/";
const WEB_GENERATED_PREFIX: &str = "app/apps/web/src/generated/";
const WEB_GENERATED_SPACING_CSS: &str = "app/apps/web/src/styles/generated-spacing.css";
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

const ALLOWED_SPACING_SCALE_PX: [u32; 14] = [0, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24, 32, 48, 72];

const WEB_TAILWIND_SPACING_PREFIXES: [&str; 41] = [
    "scroll-px",
    "scroll-py",
    "scroll-pt",
    "scroll-pr",
    "scroll-pb",
    "scroll-pl",
    "scroll-ps",
    "scroll-pe",
    "scroll-p",
    "scroll-mx",
    "scroll-my",
    "scroll-mt",
    "scroll-mr",
    "scroll-mb",
    "scroll-ml",
    "scroll-ms",
    "scroll-me",
    "scroll-m",
    "space-x",
    "space-y",
    "gap-x",
    "gap-y",
    "gap",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "ps",
    "pe",
    "p",
    "mx",
    "my",
    "mt",
    "mr",
    "mb",
    "ml",
    "ms",
    "me",
    "m",
];

const WEB_CSS_SPACING_PROPS: [&str; 39] = [
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-inline",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block",
    "padding-block-start",
    "padding-block-end",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-inline",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block",
    "margin-block-start",
    "margin-block-end",
    "gap",
    "row-gap",
    "column-gap",
    "scroll-padding",
    "scroll-padding-top",
    "scroll-padding-right",
    "scroll-padding-bottom",
    "scroll-padding-left",
    "scroll-padding-inline",
    "scroll-padding-block",
    "scroll-margin",
    "scroll-margin-top",
    "scroll-margin-right",
    "scroll-margin-bottom",
    "scroll-margin-left",
    "scroll-margin-inline",
    "scroll-margin-block",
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
const ANDROID_SPACER_SIZING_CALLS: [&str; 6] = [
    "height",
    "width",
    "size",
    "requiredHeight",
    "requiredWidth",
    "requiredSize",
];

const IOS_METHOD_SPACING_CALLS: [&str; 3] = ["padding", "contentMargins", "safeAreaPadding"];
const IOS_LABELED_SPACING_ARGS: [&str; 3] = ["spacing", "horizontalSpacing", "verticalSpacing"];
const IOS_SPACER_FRAME_LABELS: [&str; 6] = [
    "width",
    "height",
    "minWidth",
    "minHeight",
    "idealWidth",
    "idealHeight",
];

struct LocalConst {
    def_line: usize,
    raw_value: String,
}

struct IosScanCtx<'a> {
    path: &'a str,
    lexed: &'a LexedFile,
    added_lines: &'a BTreeSet<usize>,
    consts: &'a BTreeMap<String, LocalConst>,
    reported_lines: BTreeSet<usize>,
}

pub fn check_web_css_direct_spacing_values(
    path: &str,
    file_diff: &FileDiff,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with(WEB_SRC_PREFIX) || path == WEB_GENERATED_SPACING_CSS || is_test_path(path)
    {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    for (line_no, raw) in file_diff.added_lines() {
        let stripped = strip_inline_css_comments(raw);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(after_apply) = trimmed.strip_prefix("@apply")
            && after_apply
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_whitespace())
        {
            if let Some(token) = find_forbidden_tailwind_spacing_token(after_apply)
                && reported_lines.insert(line_no)
            {
                violations.push(Violation {
                    rule: WEB_SPACING_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "direct spacing utility {token:?} in CSS @apply is forbidden; use --s*u spacing tokens"
                    ),
                });
            }
            continue;
        }
        for decl in trimmed.split(';') {
            let Some((raw_prop, raw_val)) = decl.split_once(':') else {
                continue;
            };
            let prop = raw_prop.trim().to_ascii_lowercase();
            if prop.starts_with("--") || !WEB_CSS_SPACING_PROPS.contains(&prop.as_str()) {
                continue;
            }
            let val = raw_val.split('!').next().unwrap_or(raw_val).trim();
            if is_forbidden_web_css_spacing_expr(val, true) && reported_lines.insert(line_no) {
                violations.push(Violation {
                    rule: WEB_SPACING_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "direct CSS spacing {prop}: {val} is forbidden; use var(--s*u)"
                    ),
                });
            }
        }
    }
}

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
    let local_consts = collect_web_local_spacing_consts(lexed);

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
                        "direct spacing class {token:?} is forbidden; use --s*u spacing tokens"
                    ),
                });
            }
            line_no += 1;
        }
    }

    let style_spans = collect_web_style_object_spans(&lexed.code_no_strings);
    let style_target = WebStyleScanTarget {
        path,
        lexed,
        added_lines,
        consts: &local_consts,
    };
    for (span_start, span_end) in style_spans {
        scan_web_style_slice(
            style_target,
            span_start,
            span_end,
            &mut reported_lines,
            violations,
        );
    }

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if let Some((prop, value)) = find_forbidden_dom_style_assignment(
            &view.code_only,
            &view.code_no_strings,
            &local_consts,
            added_lines,
            line_no,
        ) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: WEB_SPACING_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "direct static style assignment .style.{prop} = {value} is forbidden; use var(--s*u)"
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
    let local_consts = collect_android_local_dp_consts(lexed);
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
            for (rel_off, name, c) in find_local_const_refs(args_slice, &local_consts) {
                let abs_off = open_paren + 1 + rel_off;
                let line_no = lexed.line_of_offset(abs_off);
                let report_line = if added_lines.contains(&line_no) {
                    line_no
                } else if added_lines.contains(&c.def_line) {
                    c.def_line
                } else {
                    continue;
                };
                if lexed.is_line_in_test(report_line)
                    || reported_lines.contains(&report_line)
                    || is_in_android_window_insets_context(args_slice, rel_off)
                {
                    continue;
                }
                reported_lines.insert(report_line);
                violations.push(Violation {
                    rule: ANDROID_SPACING_RULE_ID,
                    path: path.to_string(),
                    line: report_line,
                    message: format!(
                        "direct spacing local constant {name} ({}) in {call}(...) is forbidden; use AgentFlowSpacing.*",
                        c.raw_value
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
                for (inner_off, name, c) in find_local_const_refs(inner, &local_consts) {
                    let abs_off = open_paren + 1 + rel_open + 1 + inner_off;
                    let line_no = lexed.line_of_offset(abs_off);
                    let report_line = if added_lines.contains(&line_no) {
                        line_no
                    } else if added_lines.contains(&c.def_line) {
                        c.def_line
                    } else {
                        continue;
                    };
                    if lexed.is_line_in_test(report_line)
                        || reported_lines.contains(&report_line)
                        || is_in_android_window_insets_context(
                            spacer_args,
                            rel_open + 1 + inner_off,
                        )
                    {
                        continue;
                    }
                    reported_lines.insert(report_line);
                    violations.push(Violation {
                        rule: ANDROID_SPACING_RULE_ID,
                        path: path.to_string(),
                        line: report_line,
                        message: format!(
                            "direct spacing local constant {name} ({}) in Spacer({size_call}(...)) is forbidden; use AgentFlowSpacing.*",
                            c.raw_value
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
        if let Some((arg_name, lit_text)) =
            find_android_named_spacing_dp(&view.code_no_strings, &local_consts)
        {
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
    let local_consts = collect_swift_local_numeric_consts(lexed);
    let mut ctx = IosScanCtx {
        path,
        lexed,
        added_lines,
        consts: &local_consts,
        reported_lines: BTreeSet::new(),
    };

    for method in IOS_METHOD_SPACING_CALLS {
        for open_paren in find_call_open_parens(code, method, true) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            if method == "padding" && is_foundation_string_padding_args(args_slice) {
                continue;
            }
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

    for open_paren in find_call_open_parens(code, "Spacer", false) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        check_ios_spacing_args(&mut ctx, open_paren + 1, args_slice, "Spacer", violations);

        if let Some(frame_open) = find_chained_method_open_paren(code, close_paren + 1, "frame")
            && let Some(frame_close) = find_matching_paren(code, frame_open)
        {
            let frame_args = &code[frame_open + 1..frame_close];
            check_ios_spacer_frame_args(&mut ctx, frame_open + 1, frame_args, violations);
        }
    }

    for label in IOS_LABELED_SPACING_ARGS {
        for (colon_off, rhs_start, rhs_end) in find_swift_labeled_args(code, label) {
            if is_enclosing_call_safe_area_inset(code, colon_off) {
                continue;
            }
            let rhs = &code[rhs_start..rhs_end];
            check_ios_expr(&mut ctx, rhs_start, rhs, &format!("{label}:"), violations);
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
        let expr_slice = strip_swift_arg_label(seg);
        let expr_rel = expr_slice.as_ptr() as usize - seg.as_ptr() as usize;
        check_ios_expr(
            ctx,
            base_offset + seg_start + expr_rel,
            expr_slice,
            &format!("{call_name}(...)"),
            violations,
        );
    }
}

fn check_ios_spacer_frame_args(
    ctx: &mut IosScanCtx<'_>,
    base_offset: usize,
    args_slice: &str,
    violations: &mut Vec<Violation>,
) {
    for (seg_start, seg) in split_top_level_args(args_slice) {
        let Some((label, expr_slice)) = split_swift_arg_label(seg) else {
            continue;
        };
        if !IOS_SPACER_FRAME_LABELS.contains(&label) {
            continue;
        }
        let expr_rel = expr_slice.as_ptr() as usize - seg.as_ptr() as usize;
        check_ios_expr(
            ctx,
            base_offset + seg_start + expr_rel,
            expr_slice,
            "Spacer().frame(...)",
            violations,
        );
    }
}

fn check_ios_expr(
    ctx: &mut IosScanCtx<'_>,
    expr_base_offset: usize,
    expr: &str,
    context_label: &str,
    violations: &mut Vec<Violation>,
) {
    if is_ios_dynamic_geometry_expr(expr) {
        return;
    }

    for (rel_off, lit_text) in find_swift_expr_nonzero_numbers(expr) {
        let abs_off = expr_base_offset + rel_off;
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
                "direct spacing literal {lit_text} in {context_label} is forbidden; use AgentFlowSpace.*"
            ),
        });
    }

    for (rel_off, name, c) in find_local_const_refs(expr, ctx.consts) {
        let abs_off = expr_base_offset + rel_off;
        let line_no = ctx.lexed.line_of_offset(abs_off);
        let report_line = if ctx.added_lines.contains(&line_no) {
            line_no
        } else if ctx.added_lines.contains(&c.def_line) {
            c.def_line
        } else {
            continue;
        };
        if ctx.lexed.is_line_in_test(report_line) || ctx.reported_lines.contains(&report_line) {
            continue;
        }
        ctx.reported_lines.insert(report_line);
        violations.push(Violation {
            rule: IOS_SPACING_RULE_ID,
            path: ctx.path.to_string(),
            line: report_line,
            message: format!(
                "direct spacing local constant {name} ({}) in {context_label} is forbidden; use AgentFlowSpace.*",
                c.raw_value
            ),
        });
    }
}

fn is_foundation_string_padding_args(args_slice: &str) -> bool {
    for (_, seg) in split_top_level_args(args_slice) {
        if let Some((label, _)) = split_swift_arg_label(seg)
            && matches!(label, "toLength" | "withPad" | "startingAt")
        {
            return true;
        }
    }
    false
}

fn find_chained_method_open_paren(code: &str, start: usize, method: &str) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'.' {
        return None;
    }
    i += 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mbytes = method.as_bytes();
    if i + mbytes.len() > bytes.len()
        || &bytes[i..i + mbytes.len()] != mbytes
        || !is_word_end(bytes, i + mbytes.len())
    {
        return None;
    }
    i += mbytes.len();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'(' {
        Some(i)
    } else {
        None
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

        if let Some(inner) = base.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some((raw_prop, raw_val)) = inner.split_once(':') {
                let prop = raw_prop.trim().to_ascii_lowercase();
                if WEB_CSS_SPACING_PROPS.contains(&prop.as_str()) {
                    let normalized = raw_val.replace('_', " ");
                    if is_forbidden_web_css_spacing_expr(&normalized, true) {
                        return Some(token.to_string());
                    }
                }
            }
            continue;
        }

        let base = base.strip_prefix('-').unwrap_or(base);
        for prefix in WEB_TAILWIND_SPACING_PREFIXES {
            let Some(rest) = base.strip_prefix(prefix).and_then(|s| s.strip_prefix('-')) else {
                continue;
            };
            if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let inner = inner.strip_prefix("length:").unwrap_or(inner);
                if is_forbidden_web_css_spacing_expr(inner, true) {
                    return Some(token.to_string());
                }
                break;
            }
            if is_forbidden_tailwind_numeric_scale_suffix(rest) {
                return Some(token.to_string());
            }
            break;
        }
    }
    None
}

fn is_forbidden_tailwind_numeric_scale_suffix(suffix: &str) -> bool {
    if suffix.is_empty() || matches!(suffix, "auto" | "reverse") {
        return false;
    }
    if suffix == "px" {
        return true;
    }
    if !suffix.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return false;
    }
    let Some(quarter_units) = parse_decimal_to_quarter_px(suffix) else {
        return true;
    };
    !ALLOWED_SPACING_SCALE_PX.contains(&quarter_units)
}

fn parse_decimal_to_quarter_px(raw: &str) -> Option<u32> {
    let mut parts = raw.split('.');
    let int_part = parts.next()?;
    let frac_part = parts.next();
    if parts.next().is_some() {
        return None;
    }
    if int_part.is_empty() && frac_part.is_none_or(str::is_empty) {
        return None;
    }
    let whole: u32 = if int_part.is_empty() {
        0
    } else {
        int_part.parse().ok()?
    };
    let mut px = whole.checked_mul(4)?;
    if let Some(frac) = frac_part {
        let trimmed = frac.trim_end_matches('0');
        match trimmed {
            "" => {}
            "5" => px = px.checked_add(2)?,
            "25" => px = px.checked_add(1)?,
            "75" => px = px.checked_add(3)?,
            _ => return None,
        }
    }
    Some(px)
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
    if lower.contains("env(safe-area-inset-") {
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
        if bytes[i..].starts_with(b"var(") && is_word_start(bytes, i) {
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
        } else if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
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

fn collect_web_local_spacing_consts(lexed: &LexedFile) -> BTreeMap<String, LocalConst> {
    let mut out = BTreeMap::new();
    for line_no in 1..=lexed.lines.len() {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let trimmed = view.code_no_strings.trim_start();
        let after_kw = trimmed
            .strip_prefix("const ")
            .or_else(|| trimmed.strip_prefix("let "))
            .or_else(|| trimmed.strip_prefix("export const "))
            .or_else(|| trimmed.strip_prefix("export let "));
        let Some(after_kw) = after_kw else {
            continue;
        };
        let name_end = after_kw
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if name_end == 0 {
            continue;
        }
        let name = &after_kw[..name_end];
        let Some(eq_idx) = view.code_no_strings.find('=') else {
            continue;
        };
        if view.code_no_strings.as_bytes().get(eq_idx + 1) == Some(&b'=')
            || view.code_no_strings.as_bytes().get(eq_idx + 1) == Some(&b'>')
        {
            continue;
        }
        let rhs_raw = extract_inline_prop_rhs(&view.code_only[eq_idx + 1..]);
        if let Some(bad) = check_web_simple_spacing_literal(rhs_raw) {
            out.insert(
                name.to_string(),
                LocalConst {
                    def_line: line_no,
                    raw_value: bad,
                },
            );
        }
    }
    out
}

fn collect_web_style_object_spans(code_no_strings: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let bytes = code_no_strings.as_bytes();
    let mut i = 0usize;
    while i + 5 < bytes.len() {
        if &bytes[i..i + 5] == b"style" && is_word_start(bytes, i) && is_word_end(bytes, i + 5) {
            let mut after = i + 5;
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            if after < bytes.len() && bytes[after] == b'=' && bytes.get(after + 1) != Some(&b'=') {
                let mut cur = after + 1;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if cur < bytes.len()
                    && bytes[cur] == b'{'
                    && let Some(close) = find_matching_brace(code_no_strings, cur)
                {
                    spans.push((cur, close + 1));
                    i = close + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    let needle = b"CSSProperties";
    let mut j = 0usize;
    while j + needle.len() < bytes.len() {
        if &bytes[j..j + needle.len()] == needle
            && is_word_start(bytes, j)
            && is_word_end(bytes, j + needle.len())
        {
            let mut after = j + needle.len();
            while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            if after < bytes.len() && bytes[after] == b'=' {
                let mut cur = after + 1;
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if cur < bytes.len()
                    && bytes[cur] == b'{'
                    && let Some(close) = find_matching_brace(code_no_strings, cur)
                {
                    spans.push((cur, close + 1));
                    j = close + 1;
                    continue;
                }
            }
        }
        j += 1;
    }
    spans
}

fn find_matching_brace(code: &str, open_brace: usize) -> Option<usize> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut i = open_brace;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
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

#[derive(Clone, Copy)]
struct WebStyleScanTarget<'a> {
    path: &'a str,
    lexed: &'a LexedFile,
    added_lines: &'a BTreeSet<usize>,
    consts: &'a BTreeMap<String, LocalConst>,
}

fn scan_web_style_slice(
    target: WebStyleScanTarget<'_>,
    span_start: usize,
    span_end: usize,
    reported_lines: &mut BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let slice_no_str = &target.lexed.code_no_strings[span_start..span_end];
    let slice_only = &target.lexed.code_only[span_start..span_end];
    let bytes = slice_no_str.as_bytes();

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
                        let rhs_start = after + 1;
                        let (rel_s, rel_e) = extract_inline_prop_rhs_span(&slice_only[rhs_start..]);
                        let rhs_only = &slice_only[rhs_start + rel_s..rhs_start + rel_e];
                        let rhs_no_str = &slice_no_str[rhs_start + rel_s..rhs_start + rel_e];
                        let usage_line = target.lexed.line_of_offset(span_start + i);
                        if let Some((report_line, bad)) = check_web_spacing_rhs_expr(
                            rhs_only,
                            rhs_no_str,
                            target.consts,
                            target.added_lines,
                            usage_line,
                        ) && !target.lexed.is_line_in_test(report_line)
                            && reported_lines.insert(report_line)
                        {
                            violations.push(Violation {
                                rule: WEB_SPACING_RULE_ID,
                                path: target.path.to_string(),
                                line: report_line,
                                message: format!(
                                    "direct static inline spacing {prop}: {bad} is forbidden; use var(--s*u)"
                                ),
                            });
                        }
                    }
                }
            }
            i += 1;
        }
    }
}

fn find_forbidden_dom_style_assignment(
    code_only: &str,
    code_no_strings: &str,
    consts: &BTreeMap<String, LocalConst>,
    added_lines: &BTreeSet<usize>,
    line_no: usize,
) -> Option<(&'static str, String)> {
    let bytes = code_no_strings.as_bytes();
    let needle = b".style.";
    let mut i = 0usize;
    while i + needle.len() < bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let prop_start = i + needle.len();
            let prop_end = prop_start
                + bytes[prop_start..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                    .count();
            let prop = &code_no_strings[prop_start..prop_end];
            if let Some(&matched_prop) = WEB_INLINE_SPACING_PROPS.iter().find(|&&p| p == prop) {
                let mut after = prop_end;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < bytes.len()
                    && bytes[after] == b'='
                    && bytes.get(after + 1) != Some(&b'=')
                {
                    let rhs_start = after + 1;
                    let (rel_s, rel_e) = extract_inline_prop_rhs_span(&code_only[rhs_start..]);
                    let rhs_only = &code_only[rhs_start + rel_s..rhs_start + rel_e];
                    let rhs_no_str = &code_no_strings[rhs_start + rel_s..rhs_start + rel_e];
                    if let Some((_, bad)) = check_web_spacing_rhs_expr(
                        rhs_only,
                        rhs_no_str,
                        consts,
                        added_lines,
                        line_no,
                    ) {
                        return Some((matched_prop, bad));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_inline_prop_rhs(rest: &str) -> &str {
    let (s, e) = extract_inline_prop_rhs_span(rest);
    &rest[s..e]
}

fn extract_inline_prop_rhs_span(rest: &str) -> (usize, usize) {
    let trimmed = rest.trim_start();
    let lead = rest.len() - trimmed.len();
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 1;
                if let Some(ch) = trimmed[i..].chars().next() {
                    i += ch.len_utf8();
                }
                continue;
            }
            if b == q {
                quote = None;
            }
            if let Some(ch) = trimmed[i..].chars().next() {
                i += ch.len_utf8();
            } else {
                break;
            }
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' => brace_depth += 1,
            b'}' => {
                if paren_depth == 0 && brace_depth == 0 {
                    break;
                }
                brace_depth = brace_depth.saturating_sub(1);
            }
            b',' | b';' if paren_depth == 0 && brace_depth == 0 => break,
            _ => {}
        }
        i += 1;
    }
    let slice = trimmed[..i].trim_end();
    (lead, lead + slice.len())
}

fn check_web_simple_spacing_literal(rhs: &str) -> Option<String> {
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

fn check_web_spacing_rhs_expr(
    rhs_only: &str,
    rhs_no_str: &str,
    consts: &BTreeMap<String, LocalConst>,
    added_lines: &BTreeSet<usize>,
    usage_line: usize,
) -> Option<(usize, String)> {
    if rhs_only.is_empty() {
        return None;
    }
    if added_lines.contains(&usage_line) {
        if let Some(bad) = check_web_simple_spacing_literal(rhs_only) {
            return Some((usage_line, bad));
        }
        for quoted in extract_quoted_strings(rhs_only) {
            if is_forbidden_web_css_spacing_expr(quoted, true) {
                return Some((usage_line, format!("{quoted:?}")));
            }
        }
        if let Some((_, num_lit)) = find_expr_nonzero_numbers(rhs_no_str).into_iter().next() {
            return Some((usage_line, num_lit));
        }
    }
    for (_, name, c) in find_local_const_refs(rhs_no_str, consts) {
        if added_lines.contains(&usage_line) {
            return Some((usage_line, format!("{name} ({})", c.raw_value)));
        }
        if added_lines.contains(&c.def_line) {
            return Some((c.def_line, format!("{name} ({})", c.raw_value)));
        }
    }
    None
}

fn extract_quoted_strings(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if matches!(b, b'"' | b'\'' | b'`') {
            let q = b;
            let start = i + 1;
            i += 1;
            let mut has_interp = false;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 1;
                    if let Some(ch) = text[i..].chars().next() {
                        i += ch.len_utf8();
                    }
                    continue;
                }
                if q == b'`' && bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
                    has_interp = true;
                }
                if bytes[i] == q {
                    if !has_interp {
                        out.push(&text[start..i]);
                    }
                    i += 1;
                    break;
                }
                if let Some(ch) = text[i..].chars().next() {
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
        } else if let Some(ch) = text[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn find_expr_nonzero_numbers(expr: &str) -> Vec<(usize, String)> {
    let bytes = expr.as_bytes();
    let mut out = Vec::new();
    let mut bracket_depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'[' => {
                bracket_depth += 1;
                i += 1;
                continue;
            }
            b']' => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
                continue;
            }
            _ => {}
        }
        if bracket_depth > 0 {
            i += 1;
            continue;
        }
        let start_num = bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit());
        if start_num
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'.'))
        {
            let start = i;
            let mut seen_dot = false;
            while i < bytes.len() {
                if bytes[i].is_ascii_digit() || bytes[i] == b'_' {
                    i += 1;
                } else if bytes[i] == b'.'
                    && !seen_dot
                    && i + 1 < bytes.len()
                    && bytes[i + 1].is_ascii_digit()
                {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if i < bytes.len() && matches!(bytes[i], b'f' | b'F' | b'd' | b'D') {
                i += 1;
            }
            let end = i;
            let num_str = &expr[start..end];
            if is_nonzero_number_literal(num_str)
                && !is_comparison_operand(expr, start, end)
                && !is_tuple_or_member_index(expr, start)
            {
                out.push((start, num_str.to_string()));
            }
        } else {
            i += 1;
        }
    }
    out
}

fn find_swift_expr_nonzero_numbers(expr: &str) -> Vec<(usize, String)> {
    find_expr_nonzero_numbers(expr)
}

fn is_comparison_operand(expr: &str, start: usize, end: usize) -> bool {
    let before = expr[..start].trim_end();
    if before.ends_with("==")
        || before.ends_with("!=")
        || before.ends_with("<=")
        || before.ends_with(">=")
        || before.ends_with('<')
        || before.ends_with('>')
    {
        return true;
    }
    let after = expr[end..].trim_start();
    if after.starts_with("==")
        || after.starts_with("!=")
        || after.starts_with("<=")
        || after.starts_with(">=")
        || after.starts_with('<')
        || after.starts_with('>')
    {
        return true;
    }
    false
}

fn is_tuple_or_member_index(expr: &str, start: usize) -> bool {
    let before = expr[..start].trim_end();
    before.ends_with('.')
}

fn collect_android_local_dp_consts(lexed: &LexedFile) -> BTreeMap<String, LocalConst> {
    let mut out = BTreeMap::new();
    for line_no in 1..=lexed.lines.len() {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        if let Some(pos) = find_word_pos(code, "val") {
            let after_val = code[pos + 3..].trim_start();
            let name_end = after_val
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if name_end == 0 {
                continue;
            }
            let name = &after_val[..name_end];
            let Some(eq_rel) = after_val[name_end..].find('=') else {
                continue;
            };
            let eq_idx = name_end + eq_rel;
            if after_val.as_bytes().get(eq_idx + 1) == Some(&b'=') {
                continue;
            }
            let rhs = &after_val[eq_idx + 1..];
            if let Some((off, lit)) = find_nonzero_dp_literals(rhs).into_iter().next()
                && !is_in_android_window_insets_context(rhs, off)
            {
                out.insert(
                    name.to_string(),
                    LocalConst {
                        def_line: line_no,
                        raw_value: lit,
                    },
                );
            }
        }
    }
    out
}

fn collect_swift_local_numeric_consts(lexed: &LexedFile) -> BTreeMap<String, LocalConst> {
    let mut out = BTreeMap::new();
    for line_no in 1..=lexed.lines.len() {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        let trimmed = code.trim_start();
        if trimmed.starts_with("if ")
            || trimmed.starts_with("guard ")
            || trimmed.starts_with("while ")
        {
            continue;
        }
        if let Some(pos) = find_word_pos(code, "let") {
            let after_let = code[pos + 3..].trim_start();
            let name_end = after_let
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count();
            if name_end == 0 {
                continue;
            }
            let name = &after_let[..name_end];
            let Some(eq_rel) = after_let[name_end..].find('=') else {
                continue;
            };
            let eq_idx = name_end + eq_rel;
            if after_let.as_bytes().get(eq_idx + 1) == Some(&b'=') {
                continue;
            }
            let rhs = after_let[eq_idx + 1..].trim();
            if is_ios_dynamic_geometry_expr(rhs) {
                continue;
            }
            if let Some((_, lit)) = find_swift_expr_nonzero_numbers(rhs).into_iter().next() {
                out.insert(
                    name.to_string(),
                    LocalConst {
                        def_line: line_no,
                        raw_value: lit,
                    },
                );
            }
        }
    }
    out
}

fn find_word_pos(haystack: &str, word: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() {
        return None;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_local_const_refs<'a>(
    expr: &str,
    consts: &'a BTreeMap<String, LocalConst>,
) -> Vec<(usize, &'a str, &'a LocalConst)> {
    let mut out = Vec::new();
    let bytes = expr.as_bytes();
    for (name, c) in consts {
        let nbytes = name.as_bytes();
        if nbytes.is_empty() || bytes.len() < nbytes.len() {
            continue;
        }
        let mut i = 0usize;
        while i + nbytes.len() <= bytes.len() {
            if &bytes[i..i + nbytes.len()] == nbytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + nbytes.len())
            {
                let mut before = i;
                while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                    before -= 1;
                }
                let preceded_by_dot = before > 0 && bytes[before - 1] == b'.';
                let preceded_by_self =
                    preceded_by_dot && expr[..before - 1].trim_end().ends_with("Self");
                let mut after = i + nbytes.len();
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                let is_arg_label = after < bytes.len() && bytes[after] == b':';
                if (!preceded_by_dot || preceded_by_self) && !is_arg_label {
                    out.push((i, name.as_str(), c));
                }
            }
            i += 1;
        }
    }
    out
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

    for open_paren in find_call_open_parens(text, "Dp", false) {
        if let Some(close_paren) = find_matching_paren(text, open_paren) {
            let inner = text[open_paren + 1..close_paren].trim();
            if is_nonzero_number_literal(inner) {
                let dp_start = open_paren.saturating_sub(2);
                out.push((dp_start, text[dp_start..=close_paren].to_string()));
            }
        }
    }
    out.sort_by_key(|(off, _)| *off);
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

fn find_android_named_spacing_dp(
    line: &str,
    consts: &BTreeMap<String, LocalConst>,
) -> Option<(&'static str, String)> {
    let bytes = line.as_bytes();
    for arg in ANDROID_NAMED_SPACING_ARGS {
        let abytes = arg.as_bytes();
        let mut i = 0usize;
        while i + abytes.len() <= bytes.len() {
            if &bytes[i..i + abytes.len()] == abytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + abytes.len())
            {
                if is_in_android_window_insets_context(line, i) {
                    i += 1;
                    continue;
                }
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
                    if let Some((_, name, c)) =
                        find_local_const_refs(candidate, consts).into_iter().next()
                    {
                        return Some((arg, format!("{name} ({})", c.raw_value)));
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

fn split_swift_arg_label(seg: &str) -> Option<(&str, &str)> {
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
                    return Some((label, &seg[i + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_swift_arg_label(seg: &str) -> &str {
    match split_swift_arg_label(seg) {
        Some((_, expr)) => expr,
        None => seg,
    }
}

fn is_ios_dynamic_geometry_expr(expr: &str) -> bool {
    expr.contains("safeAreaInsets")
        || expr.contains("GeometryReader")
        || expr.contains("proxy.")
        || expr.contains("geometry.")
        || expr.contains("geo.")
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
                if !preceded_by_var_or_let && is_inside_parens(code, i) {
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

fn is_inside_parens(code: &str, pos: usize) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0isize;
    let mut i = pos;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            b'{' | b'}' | b';' if depth == 0 => return false,
            _ => {}
        }
    }
    false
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
            b',' if paren == 0 && bracket == 0 && brace == 0 => break,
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
                    return call_name == "safeAreaInset";
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    false
}

fn strip_inline_css_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}
