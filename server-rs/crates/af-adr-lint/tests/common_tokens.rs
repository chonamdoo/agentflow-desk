#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use af_adr_lint::common_tokens::{
    ANDROID_COMMON_TOKEN_RULE_ID, COMMON_TOKEN_MANUAL_REDEF_RULE_ID, CommonTokenGuardConfig,
    IOS_COMMON_TOKEN_RULE_ID, WEB_COMMON_TOKEN_RULE_ID, check_android_common_tokens_with_config,
    check_ios_common_tokens_with_config, check_web_css_common_tokens_with_config,
    check_web_ts_common_tokens_with_config,
};
use af_adr_lint::diff::parse_unified_diff;
use af_adr_lint::lexer::{Language, lex_source};
use af_adr_lint::lint_diff_text_with_files;

fn make_added_diff(path: &str, lines: &[&str]) -> (String, String, BTreeSet<usize>) {
    let mut diff = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    let mut content = String::new();
    let mut added = BTreeSet::new();
    for (idx, line) in lines.iter().enumerate() {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
        content.push_str(line);
        content.push('\n');
        added.insert(idx + 1);
    }
    (diff, content, added)
}

#[test]
fn manual_token_redefinition_in_web_css_rejected_and_disable_to_fail() {
    let wired_index_lines = [
        "@import \"./styles/generated-tokens.css\";",
        ":root {",
        "  --running: oklch(0.52 0.16 245);",
        "  --r-lg: 12px;",
        "  --t-body: 14px;",
        "  --op-disabled: 0.36;",
        "  --sz-control-md: 34px;",
        "}",
    ];
    let (diff_text, content, _) = make_added_diff("app/apps/web/src/index.css", &wired_index_lines);
    let mut files = BTreeMap::new();
    files.insert("app/apps/web/src/index.css".to_string(), content.clone());

    let full_violations = lint_diff_text_with_files(&diff_text, &files, false);
    let redef_count = full_violations
        .iter()
        .filter(|v| v.rule == COMMON_TOKEN_MANUAL_REDEF_RULE_ID)
        .count();
    assert_eq!(
        redef_count, 5,
        "expected 5 manual token redefinitions in wired index.css, got: {full_violations:?}"
    );

    let component_lines = [
        ":root {",
        "  --running: oklch(0.52 0.16 245);",
        "  --r-lg: 12px;",
        "}",
    ];
    let (comp_diff, comp_content, _) =
        make_added_diff("app/apps/web/src/routes/panel.css", &component_lines);
    let mut comp_files = BTreeMap::new();
    comp_files.insert(
        "app/apps/web/src/routes/panel.css".to_string(),
        comp_content,
    );
    let comp_violations = lint_diff_text_with_files(&comp_diff, &comp_files, false);
    assert_eq!(
        comp_violations
            .iter()
            .filter(|v| v.rule == COMMON_TOKEN_MANUAL_REDEF_RULE_ID)
            .count(),
        2,
        "expected 2 manual token redefinitions in component CSS, got: {comp_violations:?}"
    );

    let parsed = parse_unified_diff(&diff_text);
    let mut disabled_violations = Vec::new();
    check_web_css_common_tokens_with_config(
        "app/apps/web/src/index.css",
        &parsed[0],
        Some(&content),
        CommonTokenGuardConfig::ALL_DISABLED,
        &mut disabled_violations,
    );
    assert!(
        disabled_violations.is_empty(),
        "disable-to-fail control failed: expected 0 violations when disabled, got {disabled_violations:?}"
    );

    let (gen_diff, gen_content, _) = make_added_diff(
        "app/apps/web/src/styles/generated-tokens.css",
        &component_lines,
    );
    let mut gen_files = BTreeMap::new();
    gen_files.insert(
        "app/apps/web/src/styles/generated-tokens.css".to_string(),
        gen_content,
    );
    let gen_violations = lint_diff_text_with_files(&gen_diff, &gen_files, false);
    assert!(
        gen_violations.is_empty(),
        "generated-tokens.css must be exempt from manual redefinition lint: {gen_violations:?}"
    );
}

#[test]
fn web_direct_static_literals_rejected_and_tokens_allowed_with_disable_to_fail() {
    let bad_tsx = [
        "export function SampleCard() {",
        "  const fallback = \"oklch(0.73 0.145 240)\";",
        "  return <div className=\"rounded-[12px] text-[13px] duration-[180ms]\" style={{ borderRadius: 12 }}>{fallback}</div>;",
        "}",
    ];
    let path = "app/apps/web/src/components/sample-card.tsx";
    let (diff_text, content, added) = make_added_diff(path, &bad_tsx);
    let mut files = BTreeMap::new();
    files.insert(path.to_string(), content.clone());

    let violations = lint_diff_text_with_files(&diff_text, &files, false);
    let web_token_hits: Vec<_> = violations
        .iter()
        .filter(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID)
        .collect();
    assert!(
        web_token_hits.len() >= 2,
        "expected >=2 web-direct-design-token violations, got: {violations:?}"
    );

    let lexed = lex_source(Language::TsJs { is_jsx: true }, &content);
    let mut disabled = Vec::new();
    check_web_ts_common_tokens_with_config(
        path,
        &lexed,
        &added,
        CommonTokenGuardConfig::ALL_DISABLED,
        &mut disabled,
    );
    assert!(
        disabled.is_empty(),
        "disable-to-fail control failed for web tsx: {disabled:?}"
    );

    let good_tsx = [
        "export function CleanCard({ radiusPx }: { radiusPx: number }) {",
        "  return <div className=\"rounded-[var(--r-lg)] text-[var(--t-body)] bg-[color-mix(in_oklch,var(--running)_15%,transparent)]\" style={{ borderRadius: radiusPx }} />;",
        "}",
    ];
    let (good_diff, good_content, _) = make_added_diff(path, &good_tsx);
    let mut good_files = BTreeMap::new();
    good_files.insert(path.to_string(), good_content);
    let good_violations = lint_diff_text_with_files(&good_diff, &good_files, false);
    assert!(
        good_violations
            .iter()
            .all(|v| v.rule != WEB_COMMON_TOKEN_RULE_ID),
        "token-backed and dynamic web expressions must pass: {good_violations:?}"
    );
}

#[test]
fn android_direct_static_literals_rejected_and_dynamic_exemptions_allowed_with_disable_to_fail() {
    let path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/SampleCard.kt";
    let bad_kt = [
        "val badColor = Color(0xFF123456)",
        "val badShape = RoundedCornerShape(12.dp)",
        "val badStyle = TextStyle(fontSize = 15.sp, lineHeight = 22.sp)",
        "val badBorder = BorderStroke(2.dp, tokens.line)",
    ];
    let (diff_text, content, added) = make_added_diff(path, &bad_kt);
    let mut files = BTreeMap::new();
    files.insert(path.to_string(), content.clone());

    let violations = lint_diff_text_with_files(&diff_text, &files, false);
    let android_hits: Vec<_> = violations
        .iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .collect();
    assert_eq!(
        android_hits.len(),
        4,
        "expected 4 android-direct-design-token violations, got: {violations:?}"
    );

    let lexed = lex_source(Language::Kotlin, &content);
    let mut disabled = Vec::new();
    check_android_common_tokens_with_config(
        path,
        &lexed,
        &added,
        CommonTokenGuardConfig::ALL_DISABLED,
        &mut disabled,
    );
    assert!(
        disabled.is_empty(),
        "disable-to-fail control failed for android: {disabled:?}"
    );

    let good_kt = [
        "val goodColor = AgentFlowTokens.colors.fg",
        "val goodShape = RoundedCornerShape(AgentFlowRadius.lg)",
        "val goodBorder = BorderStroke(AgentFlowBorder.hairline, tokens.line)",
        "val insetsMod = Modifier.windowInsetsPadding(WindowInsets.navigationBars).heightIn(min = 48.dp)",
    ];
    let (good_diff, good_content, _) = make_added_diff(path, &good_kt);
    let mut good_files = BTreeMap::new();
    good_files.insert(path.to_string(), good_content);
    let good_violations = lint_diff_text_with_files(&good_diff, &good_files, false);
    assert!(
        good_violations
            .iter()
            .all(|v| v.rule != ANDROID_COMMON_TOKEN_RULE_ID),
        "token-backed and WindowInsets/touch-min Android lines must pass: {good_violations:?}"
    );
}

#[test]
fn ios_direct_static_literals_rejected_and_dynamic_exemptions_allowed_with_disable_to_fail() {
    let path = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowUI/SampleCardView.swift";
    let bad_swift = [
        "let badColor = Color(red: 0.1, green: 0.2, blue: 0.3)",
        "let badShape = RoundedRectangle(cornerRadius: 12)",
        "let badFont = Font.system(size: 15, weight: .medium)",
        "let badStroke = shape.strokeBorder(palette.line, lineWidth: 2)",
    ];
    let (diff_text, content, added) = make_added_diff(path, &bad_swift);
    let mut files = BTreeMap::new();
    files.insert(path.to_string(), content.clone());

    let violations = lint_diff_text_with_files(&diff_text, &files, false);
    let ios_hits: Vec<_> = violations
        .iter()
        .filter(|v| v.rule == IOS_COMMON_TOKEN_RULE_ID)
        .collect();
    assert_eq!(
        ios_hits.len(),
        4,
        "expected 4 ios-direct-design-token violations, got: {violations:?}"
    );

    let lexed = lex_source(Language::Swift, &content);
    let mut disabled = Vec::new();
    check_ios_common_tokens_with_config(
        path,
        &lexed,
        &added,
        CommonTokenGuardConfig::ALL_DISABLED,
        &mut disabled,
    );
    assert!(
        disabled.is_empty(),
        "disable-to-fail control failed for ios: {disabled:?}"
    );

    let good_swift = [
        "let goodColor = palette.fg",
        "let goodShape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl)",
        "let goodFont = AgentFlowFont.body",
        "let safePad = geometry.safeAreaInsets.bottom",
        "let dynamicRadius = RoundedRectangle(cornerRadius: geo.size.height * 0.5)",
    ];
    let (good_diff, good_content, _) = make_added_diff(path, &good_swift);
    let mut good_files = BTreeMap::new();
    good_files.insert(path.to_string(), good_content);
    let good_violations = lint_diff_text_with_files(&good_diff, &good_files, false);
    assert!(
        good_violations
            .iter()
            .all(|v| v.rule != IOS_COMMON_TOKEN_RULE_ID),
        "token-backed and dynamic safe-area Swift lines must pass: {good_violations:?}"
    );
}
