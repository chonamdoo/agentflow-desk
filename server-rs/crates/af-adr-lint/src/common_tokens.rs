use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::Violation;
use crate::diff::FileDiff;
use crate::lexer::{Language, LexedFile};
use crate::rules::is_test_path;
use crate::text::{is_word_end, is_word_start};
use crate::web_class_extract::extract_consumed_web_class_fragments;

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

    for (line_no, raw) in file_diff.added_lines() {
        let stripped = strip_inline_css_comments(raw);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        if config.enforce_web_direct_literals
            && !is_index_css
            && contains_color_func_call(trimmed, "oklch")
            && reported_direct.insert(line_no)
        {
            violations.push(Violation {
                rule: WEB_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message:
                    "direct oklch(...) color literal is forbidden outside SSOT CSS; use var(--*)"
                        .to_string(),
            });
        }

        for segment in extract_css_segments(trimmed) {
            for raw_decl in segment.split(';') {
                let decl = raw_decl.trim();
                let Some((raw_prop, raw_val)) = decl.split_once(':') else {
                    continue;
                };
                let prop = raw_prop.trim();
                let val = raw_val.split('!').next().unwrap_or(raw_val).trim();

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

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if (contains_color_func_call(&view.code_only, "oklch")
            || contains_color_func_call(&view.code_only, "oklab"))
            && reported_lines.insert(line_no)
        {
            violations.push(Violation {
                rule: WEB_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message:
                    "direct oklch/oklab color literal is forbidden; use CSS design token variables"
                        .to_string(),
            });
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

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if let Some(reason) = find_forbidden_inline_react_design_literal(&view.code_only) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: WEB_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: reason,
            });
        }
    }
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

    let mut reported_lines = BTreeSet::new();
    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        if is_android_dynamic_or_insets_line(code) {
            continue;
        }
        if let Some(reason) = find_forbidden_android_design_literal(code) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: ANDROID_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: reason,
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

    let mut reported_lines = BTreeSet::new();
    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        if is_ios_dynamic_or_safe_area_line(code) {
            continue;
        }
        if let Some(reason) = find_forbidden_ios_design_literal(code) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: IOS_COMMON_TOKEN_RULE_ID,
                path: path.to_string(),
                line: line_no,
                message: reason,
            });
        }
    }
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
    val.split([',', ' ', '\t']).any(|part| {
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

fn find_forbidden_tailwind_design_token(text: &str) -> Option<(String, &'static str)> {
    for raw_tok in text.split_whitespace() {
        let base = raw_tok.rsplit(':').next().unwrap_or(raw_tok);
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

fn find_forbidden_inline_react_design_literal(line: &str) -> Option<String> {
    for (prop, hint) in [
        ("borderRadius", "var(--r-*)"),
        ("fontSize", "var(--t-*)"),
        ("lineHeight", "var(--lh-*)"),
    ] {
        let Some(rhs) = extract_js_prop_value(line, prop) else {
            continue;
        };
        if rhs.contains("var(--") {
            continue;
        }
        if let Some(quoted) = strip_js_quotes(rhs) {
            let lower = quoted.trim().to_ascii_lowercase();
            if is_nonzero_css_px_or_rem_token(&lower) {
                return Some(format!(
                    "direct inline style {prop}: {rhs} is forbidden; use {hint}"
                ));
            }
        } else if prop != "lineHeight" && is_nonzero_positive_number(rhs) {
            return Some(format!(
                "direct inline style {prop}: {rhs} is forbidden; use {hint}"
            ));
        }
    }
    None
}

fn extract_js_prop_value<'a>(line: &'a str, prop: &str) -> Option<&'a str> {
    let bytes = line.as_bytes();
    let pbytes = prop.as_bytes();
    let mut i = 0usize;
    while i + pbytes.len() < bytes.len() {
        if &bytes[i..i + pbytes.len()] == pbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + pbytes.len())
        {
            let rest = line[i + pbytes.len()..].trim_start();
            if let Some(after_colon) = rest.strip_prefix(':') {
                let val_part = after_colon.trim_start();
                let end = val_part.find([',', '}', ';']).unwrap_or(val_part.len());
                let val = val_part[..end].trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
        i += 1;
    }
    None
}

fn strip_js_quotes(raw: &str) -> Option<&str> {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
}

fn is_android_dynamic_or_insets_line(code: &str) -> bool {
    code.contains("WindowInsets")
        || code.contains("imePadding")
        || code.contains("navigationBars")
        || code.contains("statusBars")
        || code.contains("systemBars")
}

fn find_forbidden_android_design_literal(code: &str) -> Option<String> {
    if contains_call_with_hex_arg(code, "Color") {
        return Some(
            "direct Color(0x...) literal is forbidden outside AgentFlowTheme.kt; use AgentFlowTokens.colors.*"
                .to_string(),
        );
    }
    for ctor in ["RoundedCornerShape", "AbsoluteRoundedCornerShape"] {
        if let Some(lit) = find_call_nonzero_dp_literal(code, ctor) {
            return Some(format!(
                "direct radius literal {lit} in {ctor}(...) is forbidden; use AgentFlowRadius.*"
            ));
        }
    }
    for prop in ["fontSize", "lineHeight"] {
        if let Some(lit) = find_named_arg_nonzero_sp_literal(code, prop) {
            return Some(format!(
                "direct typography literal {prop} = {lit} is forbidden; use MaterialTheme.typography.* or GeneratedAgentFlowTypeScale.*"
            ));
        }
    }
    for border_call in ["BorderStroke", "border"] {
        if let Some(lit) = find_call_nonzero_dp_literal(code, border_call) {
            return Some(format!(
                "direct border thickness literal {lit} in {border_call}(...) is forbidden; use AgentFlowBorder.*"
            ));
        }
    }
    None
}

fn is_ios_dynamic_or_safe_area_line(code: &str) -> bool {
    code.contains("safeAreaInsets")
        || code.contains("geometry.")
        || code.contains("geo.")
        || code.contains("proxy.")
        || code.contains("DynamicTypeSize")
}

fn find_forbidden_ios_design_literal(code: &str) -> Option<String> {
    for ctor in ["Color", "UIColor"] {
        if contains_swift_raw_color_init(code, ctor) {
            return Some(format!(
                "direct {ctor}(red:/hue:/white:...) literal is forbidden outside Theme.swift; use AgentFlowPalette"
            ));
        }
    }
    if let Some(lit) = find_swift_labeled_nonzero_number(code, "cornerRadius") {
        return Some(format!(
            "direct cornerRadius: {lit} literal is forbidden; use AgentFlowRadius.*"
        ));
    }
    if let Some(lit) = find_swift_call_first_nonzero_number(code, "cornerRadius") {
        return Some(format!(
            "direct .cornerRadius({lit}) literal is forbidden; use AgentFlowRadius.*"
        ));
    }
    if (code.contains("Font.system(") || code.contains(".system("))
        && let Some(lit) = find_swift_labeled_nonzero_number(code, "size")
    {
        return Some(format!(
            "direct system font size: {lit} literal is forbidden; use AgentFlowFont.*"
        ));
    }
    if code.contains("strokeBorder(")
        && let Some(lit) = find_swift_labeled_nonzero_number(code, "lineWidth")
    {
        return Some(format!(
            "direct strokeBorder lineWidth: {lit} literal is forbidden; use AgentFlowBorder.*"
        ));
    }
    None
}

fn contains_call_with_hex_arg(code: &str, name: &str) -> bool {
    let bytes = code.as_bytes();
    let nbytes = name.as_bytes();
    let mut i = 0usize;
    while i + nbytes.len() < bytes.len() {
        if &bytes[i..i + nbytes.len()] == nbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + nbytes.len())
        {
            let rest = code[i + nbytes.len()..].trim_start();
            if let Some(after_open) = rest.strip_prefix('(') {
                let arg = after_open.trim_start();
                if arg.starts_with("0x") || arg.starts_with("0X") {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn find_call_nonzero_dp_literal(code: &str, call: &str) -> Option<String> {
    let bytes = code.as_bytes();
    let cbytes = call.as_bytes();
    let mut i = 0usize;
    while i + cbytes.len() < bytes.len() {
        if &bytes[i..i + cbytes.len()] == cbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + cbytes.len())
        {
            let rest = code[i + cbytes.len()..].trim_start();
            if let Some(after_open) = rest.strip_prefix('(')
                && let Some(close_idx) = find_balanced_close_paren(after_open)
            {
                let args = &after_open[..close_idx];
                if let Some(lit) = find_first_nonzero_unit_literal(args, ".dp") {
                    return Some(lit);
                }
            }
        }
        i += 1;
    }
    None
}

fn find_named_arg_nonzero_sp_literal(code: &str, prop: &str) -> Option<String> {
    let bytes = code.as_bytes();
    let pbytes = prop.as_bytes();
    let mut i = 0usize;
    while i + pbytes.len() < bytes.len() {
        if &bytes[i..i + pbytes.len()] == pbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + pbytes.len())
        {
            let rest = code[i + pbytes.len()..].trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                if after_eq.starts_with('=') {
                    i += 1;
                    continue;
                }
                let rhs = after_eq.trim_start();
                let end = rhs.find([',', ')', ';']).unwrap_or(rhs.len());
                if let Some(lit) = find_first_nonzero_unit_literal(&rhs[..end], ".sp") {
                    return Some(lit);
                }
            }
        }
        i += 1;
    }
    None
}

fn find_first_nonzero_unit_literal(slice: &str, suffix: &str) -> Option<String> {
    let bytes = slice.as_bytes();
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
                    return Some(slice[num_start..suf_end].to_string());
                }
            }
        }
        pos = suf_end;
    }
    None
}

fn contains_swift_raw_color_init(code: &str, ctor: &str) -> bool {
    let bytes = code.as_bytes();
    let cbytes = ctor.as_bytes();
    let mut i = 0usize;
    while i + cbytes.len() < bytes.len() {
        if &bytes[i..i + cbytes.len()] == cbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + cbytes.len())
        {
            let rest = code[i + cbytes.len()..].trim_start();
            if let Some(after_open) = rest.strip_prefix('(') {
                let arg = after_open.trim_start();
                if arg.starts_with("red:") || arg.starts_with("hue:") || arg.starts_with("white:") {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn find_swift_labeled_nonzero_number(code: &str, label: &str) -> Option<String> {
    let bytes = code.as_bytes();
    let lbytes = label.as_bytes();
    let mut i = 0usize;
    while i + lbytes.len() < bytes.len() {
        if &bytes[i..i + lbytes.len()] == lbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + lbytes.len())
        {
            let rest = code[i + lbytes.len()..].trim_start();
            if let Some(after_colon) = rest.strip_prefix(':') {
                let rhs = after_colon.trim_start();
                if let Some(lit) = parse_leading_nonzero_number_token(rhs) {
                    return Some(lit);
                }
            }
        }
        i += 1;
    }
    None
}

fn find_swift_call_first_nonzero_number(code: &str, method: &str) -> Option<String> {
    let needle = format!(".{method}(");
    let mut pos = 0usize;
    while let Some(rel) = code[pos..].find(&needle) {
        let after = &code[pos + rel + needle.len()..];
        let trimmed = after.trim_start();
        if let Some(lit) = parse_leading_nonzero_number_token(trimmed) {
            return Some(lit);
        }
        pos += rel + needle.len();
    }
    None
}

fn parse_leading_nonzero_number_token(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut end = 0usize;
    while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    let next_ok = end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
    if !next_ok {
        return None;
    }
    let raw = &text[..end];
    if is_nonzero_positive_number(raw) {
        Some(raw.to_string())
    } else {
        None
    }
}

fn find_balanced_close_paren(after_open: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (idx, b) in after_open.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn contains_color_func_call(haystack: &str, fn_name: &str) -> bool {
    let h = haystack.as_bytes();
    let w = fn_name.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let rest = haystack[i + w.len()..].trim_start();
            if rest.starts_with('(') {
                return true;
            }
        }
        i += 1;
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

fn extract_css_segments(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut seg_start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'{' => seg_start = i + 1,
            b'}' => {
                if seg_start < i {
                    out.push(&line[seg_start..i]);
                }
                seg_start = i + 1;
            }
            _ => {}
        }
    }
    if seg_start < line.len() {
        out.push(&line[seg_start..]);
    }
    out
}
