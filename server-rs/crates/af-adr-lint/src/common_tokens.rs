use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::Violation;
use crate::diff::FileDiff;
use crate::lexer::{Language, LexedFile};
use crate::rules::is_test_path;
use crate::spacing_values::{
    collect_web_style_object_spans, extract_inline_prop_rhs_span,
    extract_quoted_strings_with_offsets, find_call_open_parens, find_expr_nonzero_numbers,
    find_kotlin_arg_end, find_matching_paren, find_nonzero_dp_literals, find_swift_labeled_args,
    find_ternary_condition_ranges, is_inside_parens, is_kotlin_decl_prefix,
    mask_kotlin_if_conditions, mask_ranges_preserve_newlines, split_swift_arg_label,
    split_top_level_args, strip_swift_arg_label,
};
use crate::text::{is_word_end, is_word_start};
use crate::web_class_extract::{extract_consumed_web_class_fragments, find_ts_stmt_end};

pub const COMMON_TOKEN_MANUAL_REDEF_RULE_ID: &str = "common-token-manual-redefinition";
pub const WEB_COMMON_TOKEN_RULE_ID: &str = "web-direct-design-token";
pub const ANDROID_COMMON_TOKEN_RULE_ID: &str = "android-direct-design-token";
pub const IOS_COMMON_TOKEN_RULE_ID: &str = "ios-direct-design-token";

const WEB_SRC_PREFIX: &str = "app/apps/web/src/";
const WEB_GENERATED_PREFIX: &str = "app/apps/web/src/generated/";
const WEB_INDEX_CSS: &str = "app/apps/web/src/index.css";
const WEB_DESIGN_SYSTEM_TS: &str = "app/apps/web/src/components/ui/design-system.ts";
const WEB_GENERATED_FILES: [&str; 2] = [
    "app/apps/web/src/styles/generated-spacing.css",
    "app/apps/web/src/styles/generated-tokens.css",
];

const WEB_INLINE_DESIGN_PROPS: [(&str, &str); 4] = [
    ("borderRadius", "var(--r-*)"),
    ("borderWidth", "var(--border-*)"),
    ("fontSize", "var(--t-*)"),
    ("lineHeight", "var(--lh-*)"),
];

const ANDROID_PREFIX: &str = "mobile/android/";
const ANDROID_SSOT_FILES: [&str; 3] = [
    "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt",
    "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowTokens.kt",
    "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/AgentFlowTheme.kt",
];

const IOS_PREFIX: &str = "mobile/ios/";
const IOS_SSOT_FILES: [&str; 3] = [
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift",
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowTokens.swift",
    "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/Theme.swift",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommonTokenGuardConfig {
    pub enforce_manual_redefinition: bool,
    pub enforce_web_direct_literals: bool,
    pub enforce_android_direct_literals: bool,
    pub enforce_ios_direct_literals: bool,
}

impl CommonTokenGuardConfig {
    pub const ALL_ENABLED: Self = Self {
        enforce_manual_redefinition: true,
        enforce_web_direct_literals: true,
        enforce_android_direct_literals: true,
        enforce_ios_direct_literals: true,
    };

    pub const ALL_DISABLED: Self = Self {
        enforce_manual_redefinition: false,
        enforce_web_direct_literals: false,
        enforce_android_direct_literals: false,
        enforce_ios_direct_literals: false,
    };
}

static OWNED_WEB_CSS_VARS: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let mut vars = BTreeSet::new();
    let colors: serde_json::Value =
        serde_json::from_str(include_str!("../../../../design/tokens/colors.json"))
            .expect("invalid design/tokens/colors.json");
    for token in colors["tokens"].as_array().expect("missing color tokens") {
        if let Some(css) = token["symbols"]["css"].as_str() {
            vars.insert(css.to_string());
        }
    }
    let primitives: serde_json::Value =
        serde_json::from_str(include_str!("../../../../design/tokens/primitives.json"))
            .expect("invalid design/tokens/primitives.json");
    for key in [
        "radii",
        "borders",
        "durations",
        "opacity",
        "component_sizes",
    ] {
        for token in primitives[key].as_array().expect("missing primitive group") {
            if let Some(css) = token["symbols"]["css"].as_str() {
                vars.insert(css.to_string());
            }
        }
    }
    for token in primitives["typography"]
        .as_array()
        .expect("missing typography tokens")
    {
        if let Some(css) = token["symbols"]["css_size"].as_str() {
            vars.insert(css.to_string());
        }
        if let Some(css) = token["symbols"]["css_line_height"].as_str() {
            vars.insert(css.to_string());
        }
    }
    if let Some(css) = primitives["motion"]["press_scale"]["symbols"]["css"].as_str() {
        vars.insert(css.to_string());
    }
    vars
});

pub fn check_web_css_common_tokens(
    path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    check_web_css_common_tokens_with_config(
        path,
        file_diff,
        content,
        CommonTokenGuardConfig::ALL_ENABLED,
        violations,
    );
}

pub fn check_web_css_common_tokens_with_config(
    path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    config: CommonTokenGuardConfig,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with(WEB_SRC_PREFIX)
        || WEB_GENERATED_FILES.contains(&path)
        || is_test_path(path)
    {
        return;
    }

    let added_lines: BTreeSet<usize> = file_diff
        .added_lines()
        .into_iter()
        .map(|(line_no, _)| line_no)
        .collect();
    if added_lines.is_empty() {
        return;
    }

    let is_index_css = path == WEB_INDEX_CSS;
    let index_css_wired = is_index_css
        && content.is_some_and(|src| {
            src.lines()
                .any(|line| line.trim() == "@import \"./styles/generated-tokens.css\";")
        });
    let enforce_redef_in_file =
        config.enforce_manual_redefinition && (!is_index_css || index_css_wired);
    let mut reported_redef = BTreeSet::new();
    let mut reported_direct = BTreeSet::new();

    if let Some(full_src) = content {
        let masked = mask_css_comments_preserve_newlines(full_src);
        let line_starts = compute_line_starts(&masked);

        if config.enforce_web_direct_literals && !is_index_css {
            for fn_name in ["oklch", "oklab"] {
                for call_off in find_color_func_call_offsets(&masked, fn_name) {
                    let call_line = offset_to_line(&line_starts, call_off);
                    let end_off = find_css_call_close_paren(&masked, call_off).unwrap_or(call_off);
                    let end_line = offset_to_line(&line_starts, end_off);
                    if let Some(report_line) =
                        first_added_in_range(&added_lines, call_line, end_line)
                        && reported_direct.insert(report_line)
                    {
                        violations.push(Violation {
                            rule: WEB_COMMON_TOKEN_RULE_ID,
                            path: path.to_string(),
                            line: report_line,
                            message: format!(
                                "direct {fn_name}(...) color literal is forbidden outside SSOT CSS; use var(--*)"
                            ),
                        });
                    }
                }
            }
        }

        for decl in parse_css_declarations(&masked) {
            let prop = masked[decl.prop_start..decl.prop_end].trim();
            let raw_val = &masked[decl.val_start..decl.val_end];
            let clean_val_slice = raw_val.split('!').next().unwrap_or(raw_val);
            let clean_trimmed_start = clean_val_slice.trim_start();
            let val_lead = clean_val_slice.len() - clean_trimmed_start.len();
            let val = clean_trimmed_start.trim_end();
            if prop.is_empty() || val.is_empty() {
                continue;
            }
            let key_line = offset_to_line(&line_starts, decl.prop_start);
            let val_nonws_start = decl.val_start + val_lead;
            let val_nonws_end = val_nonws_start + val.len();
            let val_first_line = offset_to_line(&line_starts, val_nonws_start);
            let val_last_line = offset_to_line(
                &line_starts,
                val_nonws_end.saturating_sub(1).max(val_nonws_start),
            );

            if enforce_redef_in_file && OWNED_WEB_CSS_VARS.contains(prop) {
                let report_line = first_added_in_range(&added_lines, val_first_line, val_last_line)
                    .or_else(|| added_lines.contains(&key_line).then_some(key_line));
                if let Some(line_no) = report_line
                    && reported_redef.insert((line_no, prop.to_string()))
                {
                    violations.push(Violation {
                        rule: COMMON_TOKEN_MANUAL_REDEF_RULE_ID,
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "manual redefinition of generated token {prop} is forbidden; edit design/tokens/{{colors,primitives}}.json and regenerate"
                        ),
                    });
                }
            }

            if config.enforce_web_direct_literals
                && !is_index_css
                && !prop.starts_with("--")
                && let Some(reason) = classify_forbidden_css_prop_value(prop, val)
            {
                let report_line = first_added_in_range(&added_lines, val_first_line, val_last_line)
                    .or_else(|| added_lines.contains(&key_line).then_some(key_line));
                if let Some(line_no) = report_line
                    && reported_direct.insert(line_no)
                {
                    let compact_val = val.split_whitespace().collect::<Vec<_>>().join(" ");
                    violations.push(Violation {
                        rule: WEB_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: line_no,
                        message: format!("{reason} ({prop}: {compact_val})"),
                    });
                }
            }
        }
        return;
    }

    for (line_no, raw) in file_diff.added_lines() {
        let stripped = mask_css_comments_preserve_newlines(raw);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        if config.enforce_web_direct_literals && !is_index_css {
            for fn_name in ["oklch", "oklab"] {
                if !find_color_func_call_offsets(trimmed, fn_name).is_empty()
                    && reported_direct.insert(line_no)
                {
                    violations.push(Violation {
                        rule: WEB_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "direct {fn_name}(...) color literal is forbidden outside SSOT CSS; use var(--*)"
                        ),
                    });
                }
            }
        }

        for decl in parse_css_declarations(&stripped) {
            let prop = stripped[decl.prop_start..decl.prop_end].trim();
            let raw_val = &stripped[decl.val_start..decl.val_end];
            let val = raw_val.split('!').next().unwrap_or(raw_val).trim();
            if prop.is_empty() || val.is_empty() {
                continue;
            }
            if enforce_redef_in_file
                && OWNED_WEB_CSS_VARS.contains(prop)
                && reported_redef.insert((line_no, prop.to_string()))
            {
                violations.push(Violation {
                    rule: COMMON_TOKEN_MANUAL_REDEF_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "manual redefinition of generated token {prop} is forbidden; edit design/tokens/{{colors,primitives}}.json and regenerate"
                    ),
                });
            }

            if config.enforce_web_direct_literals
                && !is_index_css
                && !prop.starts_with("--")
                && let Some(reason) = classify_forbidden_css_prop_value(prop, val)
                && reported_direct.insert(line_no)
            {
                violations.push(Violation {
                    rule: WEB_COMMON_TOKEN_RULE_ID,
                    path: path.to_string(),
                    line: line_no,
                    message: format!("{reason} ({prop}: {val})"),
                });
            }
        }
    }
}

pub fn check_web_ts_common_tokens(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    check_web_ts_common_tokens_with_config(
        path,
        lexed,
        added_lines,
        CommonTokenGuardConfig::ALL_ENABLED,
        violations,
    );
}

pub fn check_web_ts_common_tokens_with_config(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    config: CommonTokenGuardConfig,
    violations: &mut Vec<Violation>,
) {
    if !config.enforce_web_direct_literals
        || !matches!(lexed.language, Language::TsJs { .. })
        || !path.starts_with(WEB_SRC_PREFIX)
        || path.starts_with(WEB_GENERATED_PREFIX)
        || path == WEB_DESIGN_SYSTEM_TS
        || is_test_path(path)
        || added_lines.is_empty()
    {
        return;
    }

    let mut reported_lines = BTreeSet::new();

    for fn_name in ["oklch", "oklab"] {
        for call_off in find_color_func_call_offsets(&lexed.code_only, fn_name) {
            let start_line = lexed.line_of_offset(call_off);
            let end_off = find_css_call_close_paren(&lexed.code_only, call_off).unwrap_or(call_off);
            let end_line = lexed.line_of_offset(end_off);
            if let Some(report_line) = first_added_in_range(added_lines, start_line, end_line)
                && !lexed.is_line_in_test(report_line)
                && reported_lines.insert(report_line)
            {
                violations.push(Violation {
                    rule: WEB_COMMON_TOKEN_RULE_ID,
                    path: path.to_string(),
                    line: report_line,
                    message:
                        "direct oklch/oklab color literal is forbidden; use CSS design token variables"
                            .to_string(),
                });
            }
        }
    }

    for frag in extract_consumed_web_class_fragments(lexed) {
        let report_line = if added_lines.contains(&frag.literal_line) {
            frag.literal_line
        } else if added_lines.contains(&frag.consumer_line) {
            frag.consumer_line
        } else {
            continue;
        };
        if lexed.is_line_in_test(report_line) || reported_lines.contains(&report_line) {
            continue;
        }
        if let Some((token, reason)) = find_forbidden_tailwind_design_token(&frag.text) {
            reported_lines.insert(report_line);
            violations.push(Violation {
                rule: WEB_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: report_line,
                message: format!("{reason}: {token:?}"),
            });
        }
    }

    let style_spans = collect_web_style_object_spans(&lexed.code_no_strings);
    for (span_start, span_end) in style_spans {
        scan_web_style_design_slice(
            path,
            lexed,
            added_lines,
            span_start,
            span_end,
            &mut reported_lines,
            violations,
        );
    }

    scan_web_dom_style_design_assignments(
        path,
        lexed,
        added_lines,
        &mut reported_lines,
        violations,
    );
}

pub fn check_android_common_tokens(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    check_android_common_tokens_with_config(
        path,
        lexed,
        added_lines,
        CommonTokenGuardConfig::ALL_ENABLED,
        violations,
    );
}

pub fn check_android_common_tokens_with_config(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    config: CommonTokenGuardConfig,
    violations: &mut Vec<Violation>,
) {
    if !config.enforce_android_direct_literals
        || !matches!(lexed.language, Language::Kotlin)
        || !path.starts_with(ANDROID_PREFIX)
        || is_test_path(path)
        || ANDROID_SSOT_FILES.contains(&path)
        || added_lines.is_empty()
    {
        return;
    }

    let code = &lexed.code_no_strings;
    let mut reported_lines = BTreeSet::new();

    for open_paren in find_call_open_parens(code, "Color", false) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        for (seg_start, seg) in split_top_level_args(args_slice) {
            let (label_abs_off, expr_rel_in_seg, expr) = split_kotlin_named_arg(seg);
            let expr_abs_start = open_paren + 1 + seg_start + expr_rel_in_seg;
            let masked_expr = mask_kotlin_if_conditions(expr);
            for (rel_off, _) in find_hex_literals(&masked_expr) {
                let lit_line = lexed.line_of_offset(expr_abs_start + rel_off);
                let report_line = if added_lines.contains(&lit_line) {
                    lit_line
                } else if let Some(lbl_rel) = label_abs_off {
                    let lbl_line = lexed.line_of_offset(open_paren + 1 + seg_start + lbl_rel);
                    if added_lines.contains(&lbl_line) {
                        lbl_line
                    } else {
                        continue;
                    }
                } else {
                    continue;
                };
                if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                    continue;
                }
                violations.push(Violation {
                    rule: ANDROID_COMMON_TOKEN_RULE_ID,
                    path: path.to_string(),
                    line: report_line,
                    message:
                        "direct Color(0x...) literal is forbidden outside AgentFlowTheme.kt; use AgentFlowTokens.colors.*"
                            .to_string(),
                });
            }
        }
    }

    for ctor in ["RoundedCornerShape", "AbsoluteRoundedCornerShape"] {
        for open_paren in find_call_open_parens(code, ctor, false) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            for (seg_start, seg) in split_top_level_args(args_slice) {
                if is_android_insets_expr(seg) {
                    continue;
                }
                let masked_seg = mask_kotlin_if_conditions(seg);
                for (rel_off, lit) in find_nonzero_dp_literals(&masked_seg) {
                    let abs_off = open_paren + 1 + seg_start + rel_off;
                    let lit_line = lexed.line_of_offset(abs_off);
                    if !added_lines.contains(&lit_line)
                        || lexed.is_line_in_test(lit_line)
                        || !reported_lines.insert(lit_line)
                    {
                        continue;
                    }
                    violations.push(Violation {
                        rule: ANDROID_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: lit_line,
                        message: format!(
                            "direct radius literal {lit} in {ctor}(...) is forbidden; use AgentFlowRadius.*"
                        ),
                    });
                }
            }
        }
    }

    for border_call in ["BorderStroke", "border"] {
        for open_paren in find_call_open_parens(code, border_call, false) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            for (seg_start, seg) in split_top_level_args(args_slice) {
                if is_android_insets_expr(seg)
                    || seg.contains("RoundedCornerShape")
                    || seg.contains("AbsoluteRoundedCornerShape")
                {
                    continue;
                }
                let masked_seg = mask_kotlin_if_conditions(seg);
                for (rel_off, lit) in find_nonzero_dp_literals(&masked_seg) {
                    let abs_off = open_paren + 1 + seg_start + rel_off;
                    let lit_line = lexed.line_of_offset(abs_off);
                    if !added_lines.contains(&lit_line)
                        || lexed.is_line_in_test(lit_line)
                        || !reported_lines.insert(lit_line)
                    {
                        continue;
                    }
                    violations.push(Violation {
                        rule: ANDROID_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: lit_line,
                        message: format!(
                            "direct border thickness literal {lit} in {border_call}(...) is forbidden; use AgentFlowBorder.*"
                        ),
                    });
                }
            }
        }
    }

    for (prop, key_off, rhs_start, rhs_end) in
        find_android_named_args(code, &["fontSize", "lineHeight"])
    {
        let rhs = &code[rhs_start..rhs_end];
        if is_android_insets_expr(rhs) {
            continue;
        }
        let key_line = lexed.line_of_offset(key_off);
        let masked_rhs = mask_kotlin_if_conditions(rhs);
        for (rel_off, lit) in find_nonzero_unit_literals_with_offsets(&masked_rhs, ".sp") {
            let abs_off = rhs_start + rel_off;
            let val_line = lexed.line_of_offset(abs_off);
            let report_line = if added_lines.contains(&val_line) {
                val_line
            } else if added_lines.contains(&key_line) {
                key_line
            } else {
                continue;
            };
            if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                continue;
            }
            violations.push(Violation {
                rule: ANDROID_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: report_line,
                message: format!(
                    "direct typography literal {prop} = {lit} is forbidden; use MaterialTheme.typography.* or GeneratedAgentFlowTypeScale.*"
                ),
            });
        }
    }
}

pub fn check_ios_common_tokens(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    check_ios_common_tokens_with_config(
        path,
        lexed,
        added_lines,
        CommonTokenGuardConfig::ALL_ENABLED,
        violations,
    );
}

pub fn check_ios_common_tokens_with_config(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    config: CommonTokenGuardConfig,
    violations: &mut Vec<Violation>,
) {
    if !config.enforce_ios_direct_literals
        || !matches!(lexed.language, Language::Swift)
        || !path.starts_with(IOS_PREFIX)
        || is_test_path(path)
        || IOS_SSOT_FILES.contains(&path)
        || added_lines.is_empty()
    {
        return;
    }

    let code = &lexed.code_no_strings;
    let mut reported_lines = BTreeSet::new();

    for ctor in ["Color", "UIColor"] {
        for open_paren in find_call_open_parens(code, ctor, false) {
            let Some(close_paren) = find_matching_paren(code, open_paren) else {
                continue;
            };
            let args_slice = &code[open_paren + 1..close_paren];
            let segs = split_top_level_args(args_slice);
            let primary_raw_label = segs.iter().find_map(|(seg_start, seg)| {
                let (label, _) = split_swift_arg_label(seg)?;
                if matches!(label, "red" | "hue" | "white" | "displayP3Red") {
                    let lead = seg.len() - seg.trim_start().len();
                    Some(open_paren + 1 + seg_start + lead)
                } else {
                    None
                }
            });
            let Some(primary_label_abs) = primary_raw_label else {
                continue;
            };

            let mut matched_channel = false;
            for (seg_start, seg) in &segs {
                let Some((label, expr)) = split_swift_arg_label(seg) else {
                    continue;
                };
                if !matches!(
                    label,
                    "red"
                        | "green"
                        | "blue"
                        | "hue"
                        | "saturation"
                        | "brightness"
                        | "white"
                        | "displayP3Red"
                ) {
                    continue;
                }
                let expr_rel = expr.as_ptr() as usize - seg.as_ptr() as usize;
                let expr_abs_start = open_paren + 1 + seg_start + expr_rel;
                let label_lead = seg.len() - seg.trim_start().len();
                let label_line = lexed.line_of_offset(open_paren + 1 + seg_start + label_lead);
                if let Some((rel_off, _)) = find_first_numeric_token_in_expr(expr) {
                    let val_line = lexed.line_of_offset(expr_abs_start + rel_off);
                    let report_line = if added_lines.contains(&val_line) {
                        val_line
                    } else if added_lines.contains(&label_line) {
                        label_line
                    } else {
                        continue;
                    };
                    matched_channel = true;
                    if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                        continue;
                    }
                    violations.push(Violation {
                        rule: IOS_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: report_line,
                        message: format!(
                            "direct {ctor}(red:/hue:/white:/displayP3Red:...) literal is forbidden outside Theme.swift; use AgentFlowPalette"
                        ),
                    });
                }
            }

            if !matched_channel {
                let primary_line = lexed.line_of_offset(primary_label_abs);
                if added_lines.contains(&primary_line)
                    && !lexed.is_line_in_test(primary_line)
                    && reported_lines.insert(primary_line)
                {
                    violations.push(Violation {
                        rule: IOS_COMMON_TOKEN_RULE_ID,
                        path: path.to_string(),
                        line: primary_line,
                        message: format!(
                            "direct {ctor}(red:/hue:/white:/displayP3Red:...) literal is forbidden outside Theme.swift; use AgentFlowPalette"
                        ),
                    });
                }
            }
        }
    }

    for (colon_off, rhs_start, rhs_end) in find_swift_labeled_args(code, "cornerRadius") {
        let rhs = &code[rhs_start..rhs_end];
        if is_ios_dynamic_expr(rhs) {
            continue;
        }
        let key_line = lexed.line_of_offset(colon_off);
        for (rel_off, lit) in find_static_swift_nonzero_numbers(rhs) {
            let val_line = lexed.line_of_offset(rhs_start + rel_off);
            let report_line = if added_lines.contains(&val_line) {
                val_line
            } else if added_lines.contains(&key_line) {
                key_line
            } else {
                continue;
            };
            if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                continue;
            }
            violations.push(Violation {
                rule: IOS_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: report_line,
                message: format!(
                    "direct cornerRadius: {lit} literal is forbidden; use AgentFlowRadius.*"
                ),
            });
        }
    }

    for open_paren in find_call_open_parens(code, "cornerRadius", true) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        let Some((seg_start, seg)) = split_top_level_args(args_slice).into_iter().next() else {
            continue;
        };
        let expr = strip_swift_arg_label(seg);
        if is_ios_dynamic_expr(expr) {
            continue;
        }
        let expr_rel = expr.as_ptr() as usize - seg.as_ptr() as usize;
        let expr_abs_start = open_paren + 1 + seg_start + expr_rel;
        for (rel_off, lit) in find_static_swift_nonzero_numbers(expr) {
            let lit_line = lexed.line_of_offset(expr_abs_start + rel_off);
            if !added_lines.contains(&lit_line)
                || lexed.is_line_in_test(lit_line)
                || !reported_lines.insert(lit_line)
            {
                continue;
            }
            violations.push(Violation {
                rule: IOS_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: lit_line,
                message: format!(
                    "direct .cornerRadius({lit}) literal is forbidden; use AgentFlowRadius.*"
                ),
            });
        }
    }

    for open_paren in find_call_open_parens(code, "system", true) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        for (seg_start, seg) in split_top_level_args(args_slice) {
            let Some((label, expr)) = split_swift_arg_label(seg) else {
                continue;
            };
            if label != "size" || is_ios_dynamic_expr(expr) {
                continue;
            }
            let label_lead = seg.len() - seg.trim_start().len();
            let key_line = lexed.line_of_offset(open_paren + 1 + seg_start + label_lead);
            let expr_rel = expr.as_ptr() as usize - seg.as_ptr() as usize;
            let expr_abs_start = open_paren + 1 + seg_start + expr_rel;
            for (rel_off, lit) in find_static_swift_nonzero_numbers(expr) {
                let val_line = lexed.line_of_offset(expr_abs_start + rel_off);
                let report_line = if added_lines.contains(&val_line) {
                    val_line
                } else if added_lines.contains(&key_line) {
                    key_line
                } else {
                    continue;
                };
                if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                    continue;
                }
                violations.push(Violation {
                    rule: IOS_COMMON_TOKEN_RULE_ID,
                    path: path.to_string(),
                    line: report_line,
                    message: format!(
                        "direct system font size: {lit} literal is forbidden; use AgentFlowFont.*"
                    ),
                });
            }
        }
    }

    for open_paren in find_call_open_parens(code, "strokeBorder", true) {
        let Some(close_paren) = find_matching_paren(code, open_paren) else {
            continue;
        };
        let args_slice = &code[open_paren + 1..close_paren];
        for (seg_start, seg) in split_top_level_args(args_slice) {
            let Some((label, expr)) = split_swift_arg_label(seg) else {
                continue;
            };
            if label != "lineWidth" || is_ios_dynamic_expr(expr) {
                continue;
            }
            let label_lead = seg.len() - seg.trim_start().len();
            let key_line = lexed.line_of_offset(open_paren + 1 + seg_start + label_lead);
            let expr_rel = expr.as_ptr() as usize - seg.as_ptr() as usize;
            let expr_abs_start = open_paren + 1 + seg_start + expr_rel;
            for (rel_off, lit) in find_static_swift_nonzero_numbers(expr) {
                let val_line = lexed.line_of_offset(expr_abs_start + rel_off);
                let report_line = if added_lines.contains(&val_line) {
                    val_line
                } else if added_lines.contains(&key_line) {
                    key_line
                } else {
                    continue;
                };
                if lexed.is_line_in_test(report_line) || !reported_lines.insert(report_line) {
                    continue;
                }
                violations.push(Violation {
                    rule: IOS_COMMON_TOKEN_RULE_ID,
                    path: path.to_string(),
                    line: report_line,
                    message: format!(
                        "direct strokeBorder lineWidth: {lit} literal is forbidden; use AgentFlowBorder.*"
                    ),
                });
            }
        }
    }
}

fn web_design_property_names(lexed: &LexedFile, start: usize, end: usize) -> Cow<'_, [u8]> {
    let masked = &lexed.code_no_strings[start..end];
    let mut keys = Cow::Borrowed(masked.as_bytes());
    let first = lexed
        .strings
        .partition_point(|literal| literal.start_byte < start);
    for literal in &lexed.strings[first..] {
        if literal.start_byte >= end {
            break;
        }
        if literal.end_byte > end
            || !WEB_INLINE_DESIGN_PROPS
                .iter()
                .any(|(prop, _)| *prop == literal.value.as_str())
        {
            continue;
        }
        let left = literal.start_byte - start;
        let right = literal.end_byte - start;
        let prefix = masked[..left].trim_end();
        if right - left == literal.value.len() + 2
            && (prefix.is_empty() || prefix.ends_with(['{', ',']))
            && masked[right..].trim_start().starts_with(':')
        {
            let key = &mut keys.to_mut()[left..right];
            key[0] = b' ';
            key[1..=literal.value.len()].copy_from_slice(literal.value.as_bytes());
        }
    }
    keys
}

fn scan_web_style_design_slice(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    span_start: usize,
    span_end: usize,
    reported_lines: &mut BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let slice_no_str = &lexed.code_no_strings[span_start..span_end];
    let slice_only = &lexed.code_only[span_start..span_end];
    let keys = web_design_property_names(lexed, span_start, span_end);
    let bytes = keys.as_ref();

    for (prop, hint) in WEB_INLINE_DESIGN_PROPS {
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
                        let rhs_abs_start = span_start + rhs_start + rel_s;
                        let key_line = lexed.line_of_offset(span_start + i);
                        if let Some((report_line, bad)) = check_web_design_rhs_expr(
                            lexed,
                            added_lines,
                            prop,
                            rhs_abs_start,
                            rhs_only,
                            rhs_no_str,
                            key_line,
                        ) && !lexed.is_line_in_test(report_line)
                            && reported_lines.insert(report_line)
                        {
                            violations.push(Violation {
                                rule: WEB_COMMON_TOKEN_RULE_ID,
                                path: path.to_string(),
                                line: report_line,
                                message: format!(
                                    "direct inline style {prop}: {bad} is forbidden; use {hint}"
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

fn scan_web_dom_style_design_assignments(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    reported_lines: &mut BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let code_no_strings = &lexed.code_no_strings;
    let code_only = &lexed.code_only;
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
            if let Some(&(matched_prop, hint)) =
                WEB_INLINE_DESIGN_PROPS.iter().find(|&&(p, _)| p == prop)
            {
                let mut after = prop_end;
                while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                    after += 1;
                }
                if after < bytes.len()
                    && bytes[after] == b'='
                    && bytes.get(after + 1) != Some(&b'=')
                {
                    let rhs_start = after + 1;
                    let stmt_end = find_ts_stmt_end(code_no_strings, code_only, rhs_start);
                    let raw_rhs_only = &code_only[rhs_start..stmt_end];
                    let trimmed_start = raw_rhs_only.trim_start();
                    let rel_s = raw_rhs_only.len() - trimmed_start.len();
                    let rel_e = rel_s + trimmed_start.trim_end().len();
                    let rhs_only = &code_only[rhs_start + rel_s..rhs_start + rel_e];
                    let rhs_no_str = &code_no_strings[rhs_start + rel_s..rhs_start + rel_e];
                    let rhs_abs_start = rhs_start + rel_s;
                    let key_line = lexed.line_of_offset(i);
                    if let Some((report_line, bad)) = check_web_design_rhs_expr(
                        lexed,
                        added_lines,
                        matched_prop,
                        rhs_abs_start,
                        rhs_only,
                        rhs_no_str,
                        key_line,
                    ) && !lexed.is_line_in_test(report_line)
                        && reported_lines.insert(report_line)
                    {
                        violations.push(Violation {
                            rule: WEB_COMMON_TOKEN_RULE_ID,
                            path: path.to_string(),
                            line: report_line,
                            message: format!(
                                "direct static style assignment .style.{matched_prop} = {bad} is forbidden; use {hint}"
                            ),
                        });
                    }
                }
            }
        }
        i += 1;
    }
}

fn check_web_design_rhs_expr(
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    prop: &str,
    rhs_abs_start: usize,
    rhs_only: &str,
    rhs_no_str: &str,
    key_line: usize,
) -> Option<(usize, String)> {
    if rhs_only.is_empty() {
        return None;
    }
    let cond_ranges = find_ternary_condition_ranges(rhs_no_str);
    let masked_no_str = mask_ranges_preserve_newlines(rhs_no_str, &cond_ranges);
    let masked_only = mask_ranges_preserve_newlines(rhs_only, &cond_ranges);

    for (rel_off, quoted) in extract_quoted_strings_with_offsets(&masked_only) {
        let lower = quoted.trim().to_ascii_lowercase();
        if !lower.contains("var(--") && is_nonzero_css_px_or_rem_token(&lower) {
            let val_line = lexed.line_of_offset(rhs_abs_start + rel_off);
            if added_lines.contains(&val_line) {
                return Some((val_line, format!("{quoted:?}")));
            }
            if added_lines.contains(&key_line) {
                return Some((key_line, format!("{quoted:?}")));
            }
        }
    }

    if prop != "lineHeight" {
        for (rel_off, num_lit) in find_static_numeric_literals_in_branches(&masked_no_str, &[]) {
            let val_line = lexed.line_of_offset(rhs_abs_start + rel_off);
            if added_lines.contains(&val_line) {
                return Some((val_line, num_lit));
            }
            if added_lines.contains(&key_line) {
                return Some((key_line, num_lit));
            }
        }
    }
    None
}

fn classify_forbidden_css_prop_value(prop: &str, val: &str) -> Option<&'static str> {
    let lower_prop = prop.to_ascii_lowercase();
    let lower_val = val.to_ascii_lowercase();
    if lower_val.contains("var(--") {
        return None;
    }
    match lower_prop.as_str() {
        "border-radius"
        | "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-left-radius"
        | "border-bottom-right-radius" => {
            if is_nonzero_css_px_or_rem_token(&lower_val) {
                Some("direct CSS border-radius literal is forbidden; use var(--r-*)")
            } else {
                None
            }
        }
        "border-width"
        | "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => {
            if is_nonzero_css_px_or_rem_token(&lower_val) {
                Some("direct CSS border-width literal is forbidden; use var(--border-*)")
            } else {
                None
            }
        }
        "font-size" => {
            if is_nonzero_css_px_or_rem_token(&lower_val) {
                Some("direct CSS font-size literal is forbidden; use var(--t-*)")
            } else {
                None
            }
        }
        "line-height" => {
            if is_nonzero_css_px_or_rem_token(&lower_val) {
                Some("direct CSS line-height literal is forbidden; use var(--lh-*)")
            } else {
                None
            }
        }
        "transition-duration" | "animation-duration" => {
            if is_nonzero_css_ms_token(&lower_val) {
                Some("direct CSS duration literal is forbidden; use var(--dur-*)")
            } else {
                None
            }
        }
        "opacity" => {
            if is_fractional_css_opacity(&lower_val) {
                Some("direct CSS fractional opacity literal is forbidden; use var(--op-*)")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_nonzero_css_px_or_rem_token(val: &str) -> bool {
    val.split_whitespace().any(|part| {
        if let Some(num) = part.strip_suffix("px").or_else(|| part.strip_suffix("rem")) {
            is_nonzero_positive_number(num)
        } else {
            false
        }
    })
}

fn is_nonzero_css_ms_token(val: &str) -> bool {
    val.split([',', ' ', '\t', '\n', '\r']).any(|part| {
        part.trim()
            .strip_suffix("ms")
            .is_some_and(is_nonzero_positive_number)
    })
}

fn is_fractional_css_opacity(val: &str) -> bool {
    let Ok(parsed) = val.trim().parse::<f64>() else {
        return false;
    };
    parsed.is_finite() && parsed > 0.0 && parsed < 1.0
}

fn is_nonzero_positive_number(raw: &str) -> bool {
    let Ok(parsed) = raw.parse::<f64>() else {
        return false;
    };
    parsed.is_finite() && parsed > 0.0
}

fn strip_tailwind_variants(raw_tok: &str) -> &str {
    let bytes = raw_tok.as_bytes();
    let mut bracket_depth = 0usize;
    let mut last_top_colon = None;
    for (idx, &b) in bytes.iter().enumerate() {
        match b {
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            b':' if bracket_depth == 0 => last_top_colon = Some(idx),
            _ => {}
        }
    }
    match last_top_colon {
        Some(idx) => &raw_tok[idx + 1..],
        None => raw_tok,
    }
}

fn find_forbidden_tailwind_design_token(text: &str) -> Option<(String, &'static str)> {
    for raw_tok in text.split_whitespace() {
        let base = strip_tailwind_variants(raw_tok);
        let Some((prefix, bracket_rest)) = base.split_once("-[") else {
            continue;
        };
        let Some(inner) = bracket_rest.strip_suffix(']') else {
            continue;
        };
        let inner_lower = inner.to_ascii_lowercase();
        if inner_lower.contains("oklch(")
            || inner_lower.contains("oklab(")
            || inner_lower.contains("rgb(")
            || inner_lower.contains("rgba(")
            || inner_lower.contains("hsl(")
            || inner_lower.contains("hsla(")
            || inner_lower.starts_with('#')
        {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary color literal is forbidden; use var(--*)",
            ));
        }
        if inner_lower.contains("var(--") {
            continue;
        }
        if (prefix == "rounded" || prefix.starts_with("rounded-"))
            && is_nonzero_css_px_or_rem_token(&inner_lower)
        {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary radius literal is forbidden; use rounded-[var(--r-*)] or radius tokens",
            ));
        }
        if matches!(
            prefix,
            "border" | "border-t" | "border-r" | "border-b" | "border-l" | "border-x" | "border-y"
        ) && is_nonzero_css_px_or_rem_token(
            inner_lower.strip_prefix("length:").unwrap_or(&inner_lower),
        ) {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary border-width literal is forbidden; use border-[length:var(--border-*)] or border tokens",
            ));
        }
        if prefix == "text" && is_nonzero_css_px_or_rem_token(&inner_lower) {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary font-size literal is forbidden; use --t-* typography tokens",
            ));
        }
        if prefix == "leading" && is_nonzero_css_px_or_rem_token(&inner_lower) {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary line-height literal is forbidden; use --lh-* typography tokens",
            ));
        }
        if prefix == "duration" && is_nonzero_css_ms_token(&inner_lower) {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary duration literal is forbidden; use --dur-* duration tokens",
            ));
        }
        if prefix == "opacity" && is_fractional_css_opacity(&inner_lower) {
            return Some((
                raw_tok.to_string(),
                "direct Tailwind arbitrary opacity literal is forbidden; use --op-* opacity tokens",
            ));
        }
    }
    None
}

fn is_android_insets_expr(expr: &str) -> bool {
    expr.contains("WindowInsets")
        || expr.contains("imePadding")
        || expr.contains("navigationBars")
        || expr.contains("statusBars")
        || expr.contains("systemBars")
}

fn is_ios_dynamic_expr(expr: &str) -> bool {
    expr.contains("safeAreaInsets")
        || expr.contains("GeometryReader")
        || expr.contains("geometry.")
        || expr.contains("geo.")
        || expr.contains("proxy.")
        || expr.contains("DynamicTypeSize")
}

fn split_kotlin_named_arg(seg: &str) -> (Option<usize>, usize, &str) {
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
            b'=' if paren == 0
                && bracket == 0
                && brace == 0
                && bytes.get(i + 1) != Some(&b'=')
                && (i == 0 || !matches!(bytes[i - 1], b'=' | b'!' | b'<' | b'>')) =>
            {
                let lhs = seg[..i].trim();
                if !lhs.is_empty() && lhs.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
                    let lbl_start = seg.len() - seg.trim_start().len();
                    return (Some(lbl_start), i + 1, &seg[i + 1..]);
                }
            }
            _ => {}
        }
    }
    (None, 0, seg)
}

fn find_hex_literals(text: &str) -> Vec<(usize, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        if bytes[i] == b'0'
            && matches!(bytes[i + 1], b'x' | b'X')
            && is_word_start(bytes, i)
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let start = i;
            i += 2;
            while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'u' | b'U' | b'l' | b'L') {
                i += 1;
            }
            out.push((start, text[start..i].to_string()));
        } else {
            i += 1;
        }
    }
    out
}

fn find_android_named_args(
    code: &str,
    names: &[&'static str],
) -> Vec<(&'static str, usize, usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    for &arg in names {
        let abytes = arg.as_bytes();
        let mut i = 0usize;
        while i + abytes.len() <= bytes.len() {
            if &bytes[i..i + abytes.len()] == abytes
                && is_word_start(bytes, i)
                && is_word_end(bytes, i + abytes.len())
            {
                let mut before = i;
                while before > 0 && bytes[before - 1].is_ascii_whitespace() {
                    before -= 1;
                }
                let preceded_by_dot = before > 0 && bytes[before - 1] == b'.';
                if !preceded_by_dot
                    && !is_kotlin_decl_prefix(code, before)
                    && is_inside_parens(code, i)
                {
                    let mut after = i + abytes.len();
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    if after < bytes.len()
                        && bytes[after] == b'='
                        && bytes.get(after + 1) != Some(&b'=')
                    {
                        let rhs_start = after + 1;
                        let rhs_end = find_kotlin_arg_end(code, rhs_start);
                        out.push((arg, i, rhs_start, rhs_end));
                    }
                }
            }
            i += 1;
        }
    }
    out
}

fn find_nonzero_unit_literals_with_offsets(slice: &str, suffix: &str) -> Vec<(usize, String)> {
    let bytes = slice.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = slice[pos..].find(suffix) {
        let suf_start = pos + rel;
        let suf_end = suf_start + suffix.len();
        let end_ok = suf_end >= bytes.len()
            || !(bytes[suf_end].is_ascii_alphanumeric() || bytes[suf_end] == b'_');
        if end_ok && suf_start > 0 {
            let mut num_start = suf_start;
            while num_start > 0
                && (bytes[num_start - 1].is_ascii_digit() || bytes[num_start - 1] == b'.')
            {
                num_start -= 1;
            }
            let prev_ok = num_start == 0
                || !(bytes[num_start - 1].is_ascii_alphanumeric() || bytes[num_start - 1] == b'_');
            if prev_ok && num_start < suf_start {
                let num_str = &slice[num_start..suf_start];
                if is_nonzero_positive_number(num_str) {
                    out.push((num_start, slice[num_start..suf_end].to_string()));
                }
            }
        }
        pos = suf_end;
    }
    out
}

fn find_first_numeric_token_in_expr(expr: &str) -> Option<(usize, String)> {
    let bytes = expr.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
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
            return Some((start, expr[start..i].to_string()));
        }
        i += 1;
    }
    None
}

fn find_static_swift_nonzero_numbers(expr: &str) -> Vec<(usize, String)> {
    let cond_ranges = find_ternary_condition_ranges(expr);
    let masked = mask_ranges_preserve_newlines(expr, &cond_ranges);
    find_static_numeric_literals_in_branches(&masked, &["CGFloat", "Double", "Float"])
}

fn find_static_numeric_literals_in_branches(
    masked_expr: &str,
    allowed_wrappers: &[&str],
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (branch_start, branch) in split_ternary_branches(masked_expr) {
        if branch_has_dynamic_ident(branch, allowed_wrappers) {
            continue;
        }
        for (rel_off, lit) in find_expr_nonzero_numbers(branch) {
            out.push((branch_start + rel_off, lit));
        }
    }
    out
}

fn split_ternary_branches(expr: &str) -> Vec<(usize, &str)> {
    let bytes = expr.as_bytes();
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
            b'?' | b':' if paren == 0 && bracket == 0 && brace == 0 => {
                out.push((start, &expr[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= expr.len() {
        out.push((start, &expr[start..]));
    }
    out
}

fn branch_has_dynamic_ident(branch: &str, allowed_wrappers: &[&str]) -> bool {
    let bytes = branch.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &branch[start..i];
            if !allowed_wrappers.contains(&ident) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn find_color_func_call_offsets(haystack: &str, fn_name: &str) -> Vec<usize> {
    let h = haystack.as_bytes();
    let w = fn_name.as_bytes();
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
            if after < h.len() && h[after] == b'(' {
                out.push(i);
            }
        }
        i += 1;
    }
    out
}

fn find_css_call_close_paren(text: &str, fn_start: usize) -> Option<usize> {
    let open_rel = text[fn_start..].find('(')?;
    let open_abs = fn_start + open_rel;
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open_abs;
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

fn mask_css_comments_preserve_newlines(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            out.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1;
                out.push(bytes[i]);
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = Some(b);
            out.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            out.push(b' ');
            out.push(b' ');
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    out.push(b' ');
                    out.push(b' ');
                    i += 2;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                i += 1;
            }
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

struct CssDeclSpan {
    prop_start: usize,
    prop_end: usize,
    val_start: usize,
    val_end: usize,
}

fn parse_css_declarations(masked: &str) -> Vec<CssDeclSpan> {
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut stmt_start = 0usize;
    let mut paren_depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' if paren_depth == 0 => {
                stmt_start = i + 1;
            }
            b';' | b'}' if paren_depth == 0 => {
                if let Some(decl) = extract_css_decl_span(masked, stmt_start, i) {
                    out.push(decl);
                }
                stmt_start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if stmt_start < bytes.len()
        && let Some(decl) = extract_css_decl_span(masked, stmt_start, bytes.len())
    {
        out.push(decl);
    }
    out
}

fn extract_css_decl_span(masked: &str, start: usize, end: usize) -> Option<CssDeclSpan> {
    if start >= end {
        return None;
    }
    let slice = &masked[start..end];
    let trimmed_start = slice.trim_start();
    if trimmed_start.is_empty() || trimmed_start.starts_with('@') {
        return None;
    }
    let lead = slice.len() - trimmed_start.len();
    let abs_start = start + lead;
    let body = &masked[abs_start..end];
    let bytes = body.as_bytes();
    let mut paren_depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut colon_rel = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b':' if paren_depth == 0 => {
                colon_rel = Some(i);
                break;
            }
            _ => {}
        }
        i += 1;
    }
    let colon = colon_rel?;
    let prop_raw = body[..colon].trim_end();
    if prop_raw.is_empty()
        || !prop_raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return None;
    }
    let prop_end = abs_start + prop_raw.len();
    let val_start = abs_start + colon + 1;
    Some(CssDeclSpan {
        prop_start: abs_start,
        prop_end,
        val_start,
        val_end: end,
    })
}

fn compute_line_starts(src: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in src.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn offset_to_line(line_starts: &[usize], offset: usize) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(idx) => idx + 1,
        Err(idx) => idx.max(1),
    }
}

fn first_added_in_range(
    added_lines: &BTreeSet<usize>,
    start_line: usize,
    end_line: usize,
) -> Option<usize> {
    if start_line > end_line {
        return None;
    }
    added_lines.range(start_line..=end_line).next().copied()
}
