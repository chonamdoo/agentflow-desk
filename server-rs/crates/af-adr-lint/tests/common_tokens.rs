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

fn make_context_and_added_diff(
    path: &str,
    lines: &[(&str, bool)],
) -> (String, String, BTreeSet<usize>) {
    let old_count = lines.iter().filter(|(_, added)| !*added).count();
    let new_count = lines.len();
    let mut diff = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{old_count} +1,{new_count} @@\n"
    );
    let mut content = String::new();
    let mut added_set = BTreeSet::new();
    for (idx, (line, is_added)) in lines.iter().enumerate() {
        if *is_added {
            diff.push('+');
            added_set.insert(idx + 1);
        } else {
            diff.push(' ');
        }
        diff.push_str(line);
        diff.push('\n');
        content.push_str(line);
        content.push('\n');
    }
    (diff, content, added_set)
}

#[test]
fn multiline_and_value_only_edits_caught_across_all_four_targets() {
    let css_path = "app/apps/web/src/routes/panel.css";
    let css_lines = [
        ("/*", true),
        ("  --running: oklch(0.52 0.16 245);", true),
        ("  font-size: 14px;", true),
        ("*/", true),
        (":root {", false),
        ("  --running:", false),
        ("    oklch(0.52 0.16 245);", true),
        ("}", false),
        (".panel {", false),
        ("  background:", false),
        ("    oklab(0.6 0.1 -0.05);", true),
        ("  font-size:", false),
        ("    14px;", true),
        ("}", false),
    ];
    let (css_diff, css_content, _) = make_context_and_added_diff(css_path, &css_lines);
    let mut css_files = BTreeMap::new();
    css_files.insert(css_path.to_string(), css_content);
    let css_hits = lint_diff_text_with_files(&css_diff, &css_files, false);
    assert!(
        css_hits
            .iter()
            .any(|v| v.rule == COMMON_TOKEN_MANUAL_REDEF_RULE_ID && v.line == 7),
        "expected multiline --running redefinition on line 7, got: {css_hits:?}"
    );
    assert!(
        css_hits
            .iter()
            .any(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID && v.line == 11),
        "expected oklab literal on line 11, got: {css_hits:?}"
    );
    assert!(
        css_hits
            .iter()
            .any(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID && v.line == 13),
        "expected multiline font-size on line 13, got: {css_hits:?}"
    );
    assert!(
        css_hits.iter().all(|v| v.line > 4),
        "CSS block comments must not produce violations: {css_hits:?}"
    );

    let tsx_path = "app/apps/web/src/components/multiline-card.tsx";
    let tsx_lines = [
        ("export function MultilineCard() {", false),
        ("  return (", false),
        ("    <div", false),
        ("      style={{", false),
        ("        borderRadius:", false),
        ("          12,", true),
        ("      }}", false),
        ("    />", false),
        ("  );", false),
        ("}", false),
    ];
    let (tsx_diff, tsx_content, _) = make_context_and_added_diff(tsx_path, &tsx_lines);
    let mut tsx_files = BTreeMap::new();
    tsx_files.insert(tsx_path.to_string(), tsx_content);
    let tsx_hits = lint_diff_text_with_files(&tsx_diff, &tsx_files, false);
    assert!(
        tsx_hits
            .iter()
            .any(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID && v.line == 6),
        "expected multiline TSX style value-only edit on line 6, got: {tsx_hits:?}"
    );

    let kt_path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/MultilineCard.kt";
    let kt_lines = [
        ("val c = Color(", false),
        ("    color =", false),
        ("        0xFF112233", true),
        (")", false),
        ("val s = RoundedCornerShape(", false),
        ("    topStart = 12.dp,", true),
        ("    bottomEnd = AgentFlowRadius.sm", false),
        (")", false),
        ("val t = TextStyle(", false),
        ("    fontSize =", false),
        ("        15.sp,", true),
        ("    lineHeight =", false),
        ("        22.sp", true),
        (")", false),
    ];
    let (kt_diff, kt_content, _) = make_context_and_added_diff(kt_path, &kt_lines);
    let mut kt_files = BTreeMap::new();
    kt_files.insert(kt_path.to_string(), kt_content);
    let kt_hits: Vec<_> = lint_diff_text_with_files(&kt_diff, &kt_files, false)
        .into_iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .collect();
    let kt_hit_lines: Vec<usize> = kt_hits.iter().map(|v| v.line).collect();
    assert_eq!(
        kt_hit_lines,
        vec![3, 6, 11, 13],
        "expected Kotlin multiline/value-only violations on lines 3, 6, 11, 13: {kt_hits:?}"
    );

    let swift_path = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowUI/MultilineCardView.swift";
    let swift_lines = [
        ("let c1 = Color(", false),
        ("    .sRGB,", false),
        ("    red: 0.1,", true),
        ("    green: 0.2,", false),
        ("    blue: 0.3", false),
        (")", false),
        ("let c2 = UIColor(", false),
        ("    displayP3Red:", false),
        ("        0.4,", true),
        ("    green: 0.2,", false),
        ("    blue: 0.3,", false),
        ("    alpha: 1.0", false),
        (")", false),
        ("let r = RoundedRectangle(", false),
        ("    cornerRadius:", false),
        ("        12", true),
        (")", false),
        ("let f = Font.system(", false),
        ("    size:", false),
        ("        15,", true),
        ("    weight: .medium", false),
        (")", false),
        ("let b = shape.strokeBorder(", false),
        ("    palette.line,", false),
        ("    lineWidth:", false),
        ("        2", true),
        (")", false),
    ];
    let (swift_diff, swift_content, _) = make_context_and_added_diff(swift_path, &swift_lines);
    let mut swift_files = BTreeMap::new();
    swift_files.insert(swift_path.to_string(), swift_content);
    let swift_hits: Vec<_> = lint_diff_text_with_files(&swift_diff, &swift_files, false)
        .into_iter()
        .filter(|v| v.rule == IOS_COMMON_TOKEN_RULE_ID)
        .collect();
    let swift_hit_lines: Vec<usize> = swift_hits.iter().map(|v| v.line).collect();
    assert_eq!(
        swift_hit_lines,
        vec![3, 9, 16, 20, 26],
        "expected Swift multiline/value-only violations on lines 3, 9, 16, 20, 26: {swift_hits:?}"
    );
}

#[test]
fn unrelated_sibling_edit_in_legacy_multiline_call_produces_zero_false_positives() {
    let kt_path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/LegacyCard.kt";
    let kt_lines = [
        ("val s = RoundedCornerShape(", false),
        ("    topStart = 12.dp,", false),
        ("    bottomEnd = AgentFlowRadius.md", true),
        (")", false),
        ("val b = BorderStroke(", false),
        ("    width = 2.dp,", false),
        ("    color = AgentFlowTokens.colors.line", true),
        (")", false),
    ];
    let (kt_diff, kt_content, _) = make_context_and_added_diff(kt_path, &kt_lines);
    let mut kt_files = BTreeMap::new();
    kt_files.insert(kt_path.to_string(), kt_content);
    let kt_hits: Vec<_> = lint_diff_text_with_files(&kt_diff, &kt_files, false)
        .into_iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .collect();
    assert!(
        kt_hits.is_empty(),
        "editing unrelated sibling arg in legacy Kotlin call must not trigger: {kt_hits:?}"
    );

    let swift_path = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowUI/LegacyCardView.swift";
    let swift_lines = [
        ("let f = Font.system(", false),
        ("    size: 15,", false),
        ("    weight: .semibold", true),
        (")", false),
        ("let b = shape.strokeBorder(", false),
        ("    palette.line2,", true),
        ("    lineWidth: 2", false),
        (")", false),
    ];
    let (swift_diff, swift_content, _) = make_context_and_added_diff(swift_path, &swift_lines);
    let mut swift_files = BTreeMap::new();
    swift_files.insert(swift_path.to_string(), swift_content);
    let swift_hits: Vec<_> = lint_diff_text_with_files(&swift_diff, &swift_files, false)
        .into_iter()
        .filter(|v| v.rule == IOS_COMMON_TOKEN_RULE_ID)
        .collect();
    assert!(
        swift_hits.is_empty(),
        "editing unrelated sibling arg in legacy Swift call must not trigger: {swift_hits:?}"
    );
}

#[test]
fn non_style_tsx_object_exempt_and_expression_scoped_mobile_exemptions_enforced() {
    let tsx_path = "app/apps/web/src/components/terminal-view.tsx";
    let tsx_lines = [
        "export function initTerminal() {",
        "  return new Terminal({ fontSize: 12, lineHeight: 1.35, borderRadius: 8 });",
        "}",
    ];
    let (tsx_diff, tsx_content, _) = make_added_diff(tsx_path, &tsx_lines);
    let mut tsx_files = BTreeMap::new();
    tsx_files.insert(tsx_path.to_string(), tsx_content);
    let tsx_hits: Vec<_> = lint_diff_text_with_files(&tsx_diff, &tsx_files, false)
        .into_iter()
        .filter(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID)
        .collect();
    assert!(
        tsx_hits.is_empty(),
        "non-style objects like new Terminal({{ fontSize: 12 }}) must not false-positive: {tsx_hits:?}"
    );

    let kt_path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/InsetsBorder.kt";
    let kt_lines = [
        "val bad1 = Modifier.windowInsetsPadding(WindowInsets.navigationBars).border(2.dp, Color(0xFFFF0000))",
        "val bad2 = Modifier.windowInsetsPadding(WindowInsets.navigationBars).border(2.dp, tokens.line)",
    ];
    let (kt_diff, kt_content, _) = make_added_diff(kt_path, &kt_lines);
    let mut kt_files = BTreeMap::new();
    kt_files.insert(kt_path.to_string(), kt_content);
    let kt_hits: Vec<_> = lint_diff_text_with_files(&kt_diff, &kt_files, false)
        .into_iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .collect();
    assert_eq!(
        kt_hits.len(),
        2,
        "WindowInsets on same line must not exempt chained .border/.Color literals: {kt_hits:?}"
    );

    let swift_path = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowUI/GeoRadius.swift";
    let swift_lines = [
        "let ok = RoundedRectangle(cornerRadius: geo.size.height * 0.5)",
        "let bad = HStack { Text(\"x\").padding(geometry.safeAreaInsets.bottom) }.cornerRadius(12)",
    ];
    let (swift_diff, swift_content, _) = make_added_diff(swift_path, &swift_lines);
    let mut swift_files = BTreeMap::new();
    swift_files.insert(swift_path.to_string(), swift_content);
    let swift_hits: Vec<_> = lint_diff_text_with_files(&swift_diff, &swift_files, false)
        .into_iter()
        .filter(|v| v.rule == IOS_COMMON_TOKEN_RULE_ID)
        .collect();
    assert_eq!(
        swift_hits.len(),
        1,
        "geo.size.height * 0.5 must pass while chained .cornerRadius(12) on safeAreaInsets line must fail: {swift_hits:?}"
    );
    assert_eq!(swift_hits[0].line, 2);
}

#[test]
fn android_window_insets_import_and_scaffold_do_not_bypass_typography_lint() {
    let path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/SurfacesSample.kt";
    let kt_lines = [
        "import androidx.compose.foundation.layout.WindowInsets",
        "@Composable",
        "fun SampleScreen(density: Density) {",
        "    Scaffold(contentWindowInsets = WindowInsets.safeDrawing) { padding ->",
        "        Text(",
        "            text = \"Hello\",",
        "            style = TextStyle(fontSize = 15.sp, lineHeight = 22.sp),",
        "        )",
        "        val imeVisible = WindowInsets.ime.getBottom(density) > 0",
        "        if (imeVisible) {",
        "            Text(text = \"IME\", fontSize = 14.sp, lineHeight = 20.sp)",
        "        }",
        "        Box(modifier = Modifier.windowInsetsPadding(WindowInsets.navigationBars))",
        "        val safePad = WindowInsets(top = 12.dp)",
        "    }",
        "}",
    ];
    let (diff_text, content, _) = make_added_diff(path, &kt_lines);
    let mut files = BTreeMap::new();
    files.insert(path.to_string(), content);

    let hits: Vec<_> = lint_diff_text_with_files(&diff_text, &files, false)
        .into_iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .collect();
    let hit_lines: Vec<usize> = hits.iter().map(|v| v.line).collect();
    assert_eq!(
        hit_lines,
        vec![7, 11],
        "WindowInsets import, Scaffold, and conditional WindowInsets branch must NOT bypass fontSize/lineHeight lint (lines 7 & 11) while keeping WindowInsets padding/insets lines clean: {hits:?}"
    );
}

#[test]
fn fractional_border_width_manual_redef_and_direct_literals_rejected_across_platforms() {
    let index_css_path = "app/apps/web/src/index.css";
    let index_css_lines = [
        "@import \"./styles/generated-tokens.css\";",
        ":root {",
        "  --border-focus: 1.5px;",
        "}",
    ];
    let (index_diff, index_content, _) = make_added_diff(index_css_path, &index_css_lines);
    let mut index_files = BTreeMap::new();
    index_files.insert(index_css_path.to_string(), index_content);
    let index_hits = lint_diff_text_with_files(&index_diff, &index_files, false);
    assert!(
        index_hits
            .iter()
            .any(|v| v.rule == COMMON_TOKEN_MANUAL_REDEF_RULE_ID && v.line == 3),
        "manual --border-focus redefinition in wired index.css must fail: {index_hits:?}"
    );

    let comp_css_path = "app/apps/web/src/routes/focus-ring.css";
    let comp_css_lines = [
        ".bad-focus {",
        "  border-width: 1.5px;",
        "  border-bottom-width: 1.5px;",
        "}",
        ".good-focus {",
        "  border-width: var(--border-focus);",
        "  border-top-width: 0px;",
        "}",
    ];
    let (comp_diff, comp_content, _) = make_added_diff(comp_css_path, &comp_css_lines);
    let mut comp_files = BTreeMap::new();
    comp_files.insert(comp_css_path.to_string(), comp_content);
    let comp_hits: Vec<usize> = lint_diff_text_with_files(&comp_diff, &comp_files, false)
        .into_iter()
        .filter(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID)
        .map(|v| v.line)
        .collect();
    assert_eq!(
        comp_hits,
        vec![2, 3],
        "CSS fractional border-width literals must fail while var(--border-focus) and 0px pass"
    );

    let tsx_path = "app/apps/web/src/components/focus-input.tsx";
    let tsx_lines = [
        "export function FocusInput({ dynamicWidth }: { dynamicWidth: number }) {",
        "  const a = <div className=\"border-[1.5px]\" />;",
        "  const b = <div className=\"focus-visible:border-[length:1.5px]\" />;",
        "  const c = <div style={{ borderWidth: 1.5 }} />;",
        "  const ok1 = <div className=\"focus-visible:border-[length:var(--border-focus)]\" />;",
        "  const ok2 = <div style={{ borderWidth: \"var(--border-focus)\" }} />;",
        "  const ok3 = <div style={{ borderWidth: dynamicWidth }} />;",
        "  return <>{a}{b}{c}{ok1}{ok2}{ok3}</>;",
        "}",
    ];
    let (tsx_diff, tsx_content, tsx_added) = make_added_diff(tsx_path, &tsx_lines);
    let mut tsx_files = BTreeMap::new();
    tsx_files.insert(tsx_path.to_string(), tsx_content.clone());
    let tsx_hits: Vec<usize> = lint_diff_text_with_files(&tsx_diff, &tsx_files, false)
        .into_iter()
        .filter(|v| v.rule == WEB_COMMON_TOKEN_RULE_ID)
        .map(|v| v.line)
        .collect();
    assert_eq!(
        tsx_hits,
        vec![2, 3, 4],
        "TSX fractional border literals must fail while token-backed and dynamic widths pass"
    );

    let lexed_tsx = lex_source(Language::TsJs { is_jsx: true }, &tsx_content);
    let mut disabled_tsx = Vec::new();
    check_web_ts_common_tokens_with_config(
        tsx_path,
        &lexed_tsx,
        &tsx_added,
        CommonTokenGuardConfig::ALL_DISABLED,
        &mut disabled_tsx,
    );
    assert!(disabled_tsx.is_empty());

    let kt_path = "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/FocusField.kt";
    let kt_lines = [
        "val bad1 = BorderStroke(1.5.dp, tokens.ring)",
        "val bad2 = Modifier.border(width = 1.5.dp, color = tokens.ring, shape = shape)",
        "val ok = BorderStroke(AgentFlowBorder.focus, tokens.ring)",
    ];
    let (kt_diff, kt_content, _) = make_added_diff(kt_path, &kt_lines);
    let mut kt_files = BTreeMap::new();
    kt_files.insert(kt_path.to_string(), kt_content);
    let kt_hits: Vec<usize> = lint_diff_text_with_files(&kt_diff, &kt_files, false)
        .into_iter()
        .filter(|v| v.rule == ANDROID_COMMON_TOKEN_RULE_ID)
        .map(|v| v.line)
        .collect();
    assert_eq!(
        kt_hits,
        vec![1, 2],
        "Android fractional 1.5.dp border literals must fail while AgentFlowBorder.focus passes"
    );

    let swift_path = "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowUI/FocusFieldView.swift";
    let swift_lines = [
        "let bad = shape.strokeBorder(palette.ring, lineWidth: 1.5)",
        "let ok = shape.strokeBorder(palette.ring, lineWidth: AgentFlowBorder.focus)",
    ];
    let (swift_diff, swift_content, _) = make_added_diff(swift_path, &swift_lines);
    let mut swift_files = BTreeMap::new();
    swift_files.insert(swift_path.to_string(), swift_content);
    let swift_hits: Vec<usize> = lint_diff_text_with_files(&swift_diff, &swift_files, false)
        .into_iter()
        .filter(|v| v.rule == IOS_COMMON_TOKEN_RULE_ID)
        .map(|v| v.line)
        .collect();
    assert_eq!(
        swift_hits,
        vec![1],
        "iOS fractional 1.5 strokeBorder literal must fail while AgentFlowBorder.focus passes"
    );
}
