#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::design_values::{RULE_ID as GPUI_RULE_ID, is_direct_design_value_target};
use af_adr_lint::spacing_values::{
    ANDROID_SPACING_RULE_ID, IOS_SPACING_RULE_ID, WEB_SPACING_RULE_ID,
};
use af_adr_lint::{Violation, lint_diff_text};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

fn make_added_file_diff(path: &str, body: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let count = lines.len();
    let mut diff = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    );
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

fn has_rule(violations: &[Violation], rule: &str) -> bool {
    violations.iter().any(|v| v.rule == rule)
}

fn run_cli_diff(diff: &str) -> (i32, String) {
    let id = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("af-adr-lint-spacing-cli-{pid}-{id}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    let diff_path = dir.join("sample.diff");
    fs::write(&diff_path, diff).expect("write diff");

    let bin = PathBuf::from(env!("CARGO_BIN_EXE_af-adr-lint"));
    let output = Command::new(bin)
        .args(["--repo-root"])
        .arg(&dir)
        .args(["--diff-file"])
        .arg(&diff_path)
        .output()
        .expect("run af-adr-lint");

    let _ = fs::remove_dir_all(&dir);
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code().unwrap_or(-1), combined)
}

#[test]
fn web_blocks_arbitrary_non_scale_inline_css_and_bypasses_while_allowing_closed_exceptions() {
    let blocked_cases = [
        (
            "arbitrary-px",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"p-[17px] gap-[11px]\">ok</div>;\n}",
        ),
        (
            "variant-negative-arbitrary",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"sm:-mt-[10px]\">ok</div>;\n}",
        ),
        (
            "non-scale-decimal-utility",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"p-4.25\">ok</div>;\n}",
        ),
        (
            "non-scale-int-utility",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"p-7 gap-11\">ok</div>;\n}",
        ),
        (
            "arbitrary-css-property",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"[padding:17px]\">ok</div>;\n}",
        ),
        (
            "safe-area-spoof",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div className=\"p-[safe-area-17px]\">ok</div>;\n}",
        ),
        (
            "inline-style-num",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div style={{ padding: 12 }}>ok</div>;\n}",
        ),
        (
            "inline-style-str",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard() {\n  return <div style={{ gap: \"10px\" }}>ok</div>;\n}",
        ),
        (
            "inline-style-ternary",
            "app/apps/web/src/components/sample-card.tsx",
            "export function SampleCard({ c }: { c: boolean }) {\n  return <div style={{ padding: c ? 12 : 16 }}>ok</div>;\n}",
        ),
        (
            "inline-style-local-const",
            "app/apps/web/src/components/sample-card.tsx",
            "const PAD = \"17px\";\nexport function SampleCard() {\n  return <div style={{ padding: PAD }}>ok</div>;\n}",
        ),
        (
            "dom-style-assignment",
            "app/apps/web/src/components/sample-card.tsx",
            "export function setPad(el: HTMLElement) {\n  el.style.padding = \"12px\";\n}",
        ),
        (
            "index-css-direct-px",
            "app/apps/web/src/index.css",
            ".new-panel {\n  padding: 17px;\n}",
        ),
        (
            "index-css-single-line-block",
            "app/apps/web/src/index.css",
            ".new-card { padding: 17px; }",
        ),
        (
            "index-css-space-before-colon",
            "app/apps/web/src/index.css",
            ".new-card { padding : 17px; }",
        ),
        (
            "index-css-pseudo-single-line-block",
            "app/apps/web/src/index.css",
            ".btn:hover { gap: 12px; }",
        ),
        (
            "index-css-apply-non-scale",
            "app/apps/web/src/index.css",
            ".new-panel {\n  @apply p-7;\n}",
        ),
        (
            "index-css-single-line-apply",
            "app/apps/web/src/index.css",
            ".new-card { @apply p-[17px]; }",
        ),
    ];

    for (label, path, body) in blocked_cases {
        let diff = make_added_file_diff(path, body);
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, WEB_SPACING_RULE_ID),
            "expected {WEB_SPACING_RULE_ID} for {label}, got: {violations:?}"
        );
    }

    let allowed_tsx = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        concat!(
            "const THRESHOLD = 2;\n",
            "export const LABELS = { padding: \"여백\", gap: \"간격\", pr: \"pr-1040\" };\n",
            "export function SampleCard({ indent, count }: { indent: number; count: number }) {\n",
            "  const floating = shift({ padding: 8 });\n",
            "  const virt = useVirtualizer({ gap: 8 });\n",
            "  return (\n",
            "    <div\n",
            "      id=\"pr-1040\"\n",
            "      data-testid=\"p-7\"\n",
            "      data-k=\"p-[한글]\"\n",
            "      className=\"p-0 p-0.5 p-1 p-1.5 p-2 p-2.5 p-3 p-3.5 p-4 p-5 p-6 p-8 p-12 p-18 mx-auto space-x-reverse p-[var(--s4u)] [padding:var(--s3u)] gap-[var(--s2u)] p-[0px] pb-[max(1rem,env(safe-area-inset-bottom))] rounded-[12px]\"\n",
            "      style={{\n",
            "        padding: \"var(--s3u)\",\n",
            "        gap: count > THRESHOLD ? \"var(--s2u)\" : \"var(--s1u)\",\n",
            "        marginTop: 0,\n",
            "        paddingLeft: indent,\n",
            "        paddingBottom: \"env(safe-area-inset-bottom)\",\n",
            "      }}\n",
            "    >\n",
            "      <a href=\"m-11\">{floating}{virt}</a>\n",
            "    </div>\n",
            "  );\n",
            "}",
        ),
    );
    let allowed_tsx_violations = lint_diff_text(&allowed_tsx, false);
    assert!(
        !has_rule(&allowed_tsx_violations, WEB_SPACING_RULE_ID),
        "unexpected violation on allowed tsx: {allowed_tsx_violations:?}"
    );

    let allowed_css = make_added_file_diff(
        "app/apps/web/src/index.css",
        concat!(
            ".clean-panel {\n",
            "  padding: var(--s4u);\n",
            "  margin: 0 auto;\n",
            "  gap: var(--s2u);\n",
            "  padding-bottom: max(var(--s4u), env(safe-area-inset-bottom));\n",
            "}",
        ),
    );
    let allowed_css_violations = lint_diff_text(&allowed_css, false);
    assert!(
        !has_rule(&allowed_css_violations, WEB_SPACING_RULE_ID),
        "unexpected violation on allowed css: {allowed_css_violations:?}"
    );
}

#[test]
fn android_blocks_direct_dp_constructor_spacer_and_local_const_while_allowing_closed_exceptions() {
    let blocked_cases = [
        (
            "padding-dp",
            "fun Sample() {\n    Box(modifier = Modifier.padding(12.dp))\n}",
        ),
        (
            "multiline-padding",
            "fun Sample() {\n    Box(\n        modifier = Modifier.padding(\n            horizontal = 16.dp,\n            vertical = 8.dp,\n        ),\n    )\n}",
        ),
        (
            "spaced-by",
            "fun Sample() {\n    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {}\n}",
        ),
        (
            "dp-constructor",
            "fun Sample() {\n    Box(modifier = Modifier.padding(Dp(12f)))\n}",
        ),
        (
            "spacer-height",
            "fun Sample() {\n    Spacer(Modifier.height(10.dp))\n}",
        ),
        (
            "spacer-required-height",
            "fun Sample() {\n    Spacer(Modifier.requiredHeight(12.dp))\n}",
        ),
        (
            "spacer-required-width",
            "fun Sample() {\n    Spacer(Modifier.requiredWidth(8.dp))\n}",
        ),
        (
            "local-const-dp",
            "fun Sample() {\n    val pad = 12.dp\n    Box(modifier = Modifier.padding(pad))\n}",
        ),
        (
            "named-arg-after-window-insets",
            "fun Sample() {\n    Row(modifier = Modifier.windowInsetsPadding(WindowInsets.statusBars), horizontalSpacing = 8.dp) {}\n}",
        ),
        (
            "multiline-named-arg",
            "fun Sample() {\n    FlowRow(\n        horizontalSpacing =\n            8.dp,\n    ) {}\n}",
        ),
        (
            "if-branch-direct-dp",
            "fun Sample(maxWidth: Dp) {\n    Box(modifier = Modifier.padding(if (maxWidth < 600.dp) 8.dp else AgentFlowSpacing.s4u))\n}",
        ),
    ];

    for (label, body) in blocked_cases {
        let diff = make_added_file_diff(
            "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
            body,
        );
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, ANDROID_SPACING_RULE_ID),
            "expected {ANDROID_SPACING_RULE_ID} for {label}, got: {violations:?}"
        );
    }

    let allowed = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        concat!(
            "fun Sample(maxWidth: Dp) {\n",
            "    val isCompact = maxWidth < 600.dp\n",
            "    val shape = RoundedCornerShape(12.dp)\n",
            "    val border = BorderStroke(1.dp, Color.Black)\n",
            "    val insets = WindowInsets(top = 8.dp)\n",
            "    Icon(modifier = Modifier.size(18.dp))\n",
            "    Box(\n",
            "        modifier = Modifier\n",
            "            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)\n",
            "            .windowInsetsPadding(WindowInsets.statusBars)\n",
            "            .padding(0.dp)\n",
            "            .padding(if (isCompact) AgentFlowSpacing.s2u else AgentFlowSpacing.s4u)\n",
            "            .padding(if (maxWidth < 600.dp) AgentFlowSpacing.s2u else AgentFlowSpacing.s4u)\n",
            "            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),\n",
            "    )\n",
            "    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {}\n",
            "}",
        ),
    );
    assert!(
        !has_rule(&lint_diff_text(&allowed, false), ANDROID_SPACING_RULE_ID),
        "unexpected violation: {:?}",
        lint_diff_text(&allowed, false)
    );

    let ssot_generated = make_added_file_diff(
        "mobile/android/core/designsystem/src/main/kotlin/com/agentflow/mobile/core/designsystem/theme/GeneratedAgentFlowSpacing.kt",
        "internal object GeneratedAgentFlowSpacing {\n    val s3u = 12.dp\n}",
    );
    assert!(!has_rule(
        &lint_diff_text(&ssot_generated, false),
        ANDROID_SPACING_RULE_ID
    ));
}

#[test]
fn ios_blocks_direct_spacing_bypasses_while_allowing_closed_exceptions_and_foundation_padding() {
    let blocked_cases = [
        (
            "padding-direct",
            "struct SampleView: View {\n    var body: some View {\n        Text(\"ok\").padding(12)\n    }\n}",
        ),
        (
            "padding-edge",
            "struct SampleView: View {\n    var body: some View {\n        Text(\"ok\").padding(.horizontal, 16)\n    }\n}",
        ),
        (
            "vstack-spacing",
            "struct SampleView: View {\n    var body: some View {\n        VStack(spacing: 8) {\n            Text(\"ok\")\n        }\n    }\n}",
        ),
        (
            "multiline-labeled-spacing",
            "struct SampleView: View {\n    var body: some View {\n        VStack(\n            spacing:\n                8\n        ) {\n            Text(\"ok\")\n        }\n    }\n}",
        ),
        (
            "spacer-min-length",
            "struct SampleView: View {\n    var body: some View {\n        Spacer(minLength: 12)\n    }\n}",
        ),
        (
            "spacer-frame-height",
            "struct SampleView: View {\n    var body: some View {\n        Spacer().frame(height: 12)\n    }\n}",
        ),
        (
            "ternary-spacing",
            "struct SampleView: View {\n    let isCompact: Bool\n    var body: some View {\n        Text(\"ok\").padding(isCompact ? 8 : 12)\n    }\n}",
        ),
        (
            "arithmetic-spacing",
            "struct SampleView: View {\n    var body: some View {\n        VStack(spacing: AgentFlowSpace.u2 + 2) {\n            Text(\"ok\")\n        }\n    }\n}",
        ),
        (
            "local-const-spacing",
            "struct SampleView: View {\n    var body: some View {\n        let gap: CGFloat = 12\n        VStack(spacing: gap) {\n            Text(\"ok\")\n        }\n    }\n}",
        ),
        (
            "safe-area-padding-not-exempt",
            "struct SampleView: View {\n    var body: some View {\n        VStack(spacing: 0) {\n            Text(\"ok\")\n        }.safeAreaPadding(.top, 12)\n    }\n}",
        ),
    ];

    for (label, body) in blocked_cases {
        let diff = make_added_file_diff(
            "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
            body,
        );
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, IOS_SPACING_RULE_ID),
            "expected {IOS_SPACING_RULE_ID} for {label}, got: {violations:?}"
        );
    }

    let allowed = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
        concat!(
            "struct SampleView: View {\n",
            "    let count: Int\n",
            "    let items: [String]\n",
            "    var body: some View {\n",
            "        let maxVisible = 3\n",
            "        let hasItems = items.prefix(3).isEmpty\n",
            "        let padded = \"x\".padding(toLength: 10, withPad: \" \", startingAt: 0)\n",
            "        GeometryReader { proxy in\n",
            "            VStack(spacing: items.prefix(maxVisible).isEmpty ? AgentFlowSpace.u1 : AgentFlowSpace.u2) {\n",
            "                VStack(spacing: hasItems ? AgentFlowSpace.u1 : AgentFlowSpace.u2) {\n",
            "                    Spacer()\n",
            "                    Spacer(minLength: 0)\n",
            "                    Spacer().frame(height: AgentFlowSpace.u2)\n",
            "                    Image(systemName: \"star\").frame(width: 16, height: 16)\n",
            "                    RoundedRectangle(cornerRadius: 12).strokeBorder(Color.gray, lineWidth: 1)\n",
            "                    Text(padded)\n",
            "                        .padding(0)\n",
            "                        .padding(items.prefix(3).isEmpty ? AgentFlowSpace.u1 : AgentFlowSpace.u2)\n",
            "                        .padding(.horizontal, AgentFlowSpace.u4)\n",
            "                        .padding(.horizontal, proxy.size.width * 0.05)\n",
            "                        .padding(.top, proxy.safeAreaInsets.top)\n",
            "                        .frame(minWidth: 44, minHeight: 44)\n",
            "                }\n",
            "            }\n",
            "            .safeAreaInset(edge: .bottom, spacing: 0) {\n",
            "                Color.clear\n",
            "            }\n",
            "        }\n",
            "    }\n",
            "}",
        ),
    );
    let allowed_violations = lint_diff_text(&allowed, false);
    assert!(
        !has_rule(&allowed_violations, IOS_SPACING_RULE_ID),
        "unexpected violation: {allowed_violations:?}"
    );

    let ssot_generated = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/GeneratedAgentFlowSpace.swift",
        "enum GeneratedAgentFlowSpace {\n    static let u3: CGFloat = 12\n}",
    );
    assert!(!has_rule(
        &lint_diff_text(&ssot_generated, false),
        IOS_SPACING_RULE_ID
    ));
}

#[test]
fn gpui_generated_spacing_is_ssot_and_cli_blocks_all_four_platform_negative_controls() {
    assert!(!is_direct_design_value_target(
        "experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs"
    ));

    let cases = [
        (
            "web",
            make_added_file_diff(
                "app/apps/web/src/components/neg.tsx",
                "export const Neg = () => <div className=\"p-[17px]\">x</div>;",
            ),
            WEB_SPACING_RULE_ID,
        ),
        (
            "gpui",
            make_added_file_diff(
                "experiments/desk-gpui/crates/desk-gpui/src/neg_view.rs",
                "fn neg() -> gpui::Div {\n    gpui::div().p(gpui::px(12.0))\n}",
            ),
            GPUI_RULE_ID,
        ),
        (
            "android",
            make_added_file_diff(
                "mobile/android/app/src/main/kotlin/Neg.kt",
                "fun neg() {\n    Box(Modifier.padding(12.dp))\n}",
            ),
            ANDROID_SPACING_RULE_ID,
        ),
        (
            "ios",
            make_added_file_diff(
                "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/Neg.swift",
                "struct Neg: View {\n    var body: some View {\n        VStack(spacing: 8) { Text(\"x\").padding(12) }\n    }\n}",
            ),
            IOS_SPACING_RULE_ID,
        ),
    ];

    for (platform, diff, expected_rule) in cases {
        let (rc, output) = run_cli_diff(&diff);
        assert_ne!(
            rc, 0,
            "{platform} negative control must fail af-adr-lint CLI; output:\n{output}"
        );
        assert!(
            output.contains(expected_rule),
            "{platform} negative control output missing {expected_rule}:\n{output}"
        );
    }

    let utf8_korean = make_added_file_diff(
        "app/apps/web/src/components/labels.ts",
        "export const LABELS = { padding: \"여백\", gap: \"간격\" };\nexport const CLASS = \"p-[한글]\";",
    );
    let (rc, output) = run_cli_diff(&utf8_korean);
    assert_eq!(
        rc, 0,
        "UTF-8 Korean strings must not crash or false-positive; output:\n{output}"
    );
}

#[test]
fn multiline_value_only_diffs_are_caught_on_web_and_android() {
    let web_multiline_num = concat!(
        "diff --git a/app/apps/web/src/components/card.tsx b/app/apps/web/src/components/card.tsx\n",
        "--- a/app/apps/web/src/components/card.tsx\n",
        "+++ b/app/apps/web/src/components/card.tsx\n",
        "@@ -1,6 +1,6 @@\n",
        " export function Card() {\n",
        "   return (\n",
        "     <div style={{\n",
        "       padding:\n",
        "-        \"var(--s2u)\",\n",
        "+        17,\n",
        "     }} />\n",
        "   );\n",
        " }\n",
    );
    let web_num_violations = lint_diff_text(web_multiline_num, false);
    assert!(
        web_num_violations
            .iter()
            .any(|v| v.rule == WEB_SPACING_RULE_ID && v.line == 5),
        "expected line 5 violation for web multiline value-only diff, got: {web_num_violations:?}"
    );

    let web_multiline_ternary = concat!(
        "diff --git a/app/apps/web/src/components/card.tsx b/app/apps/web/src/components/card.tsx\n",
        "--- a/app/apps/web/src/components/card.tsx\n",
        "+++ b/app/apps/web/src/components/card.tsx\n",
        "@@ -1,8 +1,8 @@\n",
        " export function Card({ isCompact }: { isCompact: boolean }) {\n",
        "   return (\n",
        "     <div style={{\n",
        "       padding: isCompact\n",
        "         ? \"var(--s1u)\"\n",
        "-        : \"var(--s2u)\",\n",
        "+        : 17,\n",
        "     }} />\n",
        "   );\n",
        " }\n",
    );
    let web_ternary_violations = lint_diff_text(web_multiline_ternary, false);
    assert!(
        web_ternary_violations
            .iter()
            .any(|v| v.rule == WEB_SPACING_RULE_ID && v.line == 6),
        "expected line 6 violation for web multiline ternary diff, got: {web_ternary_violations:?}"
    );

    let android_multiline_named = concat!(
        "diff --git a/mobile/android/feature/home/src/main/kotlin/SampleScreen.kt b/mobile/android/feature/home/src/main/kotlin/SampleScreen.kt\n",
        "--- a/mobile/android/feature/home/src/main/kotlin/SampleScreen.kt\n",
        "+++ b/mobile/android/feature/home/src/main/kotlin/SampleScreen.kt\n",
        "@@ -1,6 +1,6 @@\n",
        " fun Sample() {\n",
        "     FlowRow(\n",
        "         horizontalSpacing =\n",
        "-            AgentFlowSpacing.s2u,\n",
        "+            8.dp,\n",
        "     ) {}\n",
        " }\n",
    );
    let android_violations = lint_diff_text(android_multiline_named, false);
    assert!(
        android_violations
            .iter()
            .any(|v| v.rule == ANDROID_SPACING_RULE_ID && v.line == 4),
        "expected line 4 violation for android multiline named arg diff, got: {android_violations:?}"
    );
}

#[test]
fn local_const_resolution_respects_lexical_scope_across_swift_kotlin_and_web() {
    let swift_scoped = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/ScopedView.swift",
        concat!(
            "struct ScopedView: View {\n",
            "    func helper() -> CGFloat {\n",
            "        let pad: CGFloat = 17\n",
            "        return pad\n",
            "    }\n",
            "    func row(pad: CGFloat) -> some View {\n",
            "        Text(\"ok\").padding(pad)\n",
            "    }\n",
            "    var body: some View {\n",
            "        row(pad: AgentFlowSpace.u2)\n",
            "    }\n",
            "}\n",
            "struct ShadowedView: View {\n",
            "    let pad: CGFloat = 17\n",
            "    func row(pad: CGFloat) -> some View {\n",
            "        Text(\"ok\").padding(pad)\n",
            "    }\n",
            "    var body: some View {\n",
            "        row(pad: AgentFlowSpace.u2)\n",
            "    }\n",
            "}",
        ),
    );
    let swift_violations = lint_diff_text(&swift_scoped, false);
    assert!(
        !has_rule(&swift_violations, IOS_SPACING_RULE_ID),
        "cross-scope or shadowed Swift local const should not false-positive: {swift_violations:?}"
    );

    let kotlin_scoped = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/ScopedScreen.kt",
        concat!(
            "fun helper(): Dp {\n",
            "    val pad = 17.dp\n",
            "    return pad\n",
            "}\n",
            "fun Card(pad: Dp) {\n",
            "    Box(modifier = Modifier.padding(pad))\n",
            "}\n",
            "fun ShadowedCard() {\n",
            "    val pad = 17.dp\n",
            "    run {\n",
            "        val pad = AgentFlowSpacing.s2u\n",
            "        Box(modifier = Modifier.padding(pad))\n",
            "    }\n",
            "}",
        ),
    );
    let kotlin_violations = lint_diff_text(&kotlin_scoped, false);
    assert!(
        !has_rule(&kotlin_violations, ANDROID_SPACING_RULE_ID),
        "cross-scope or shadowed Kotlin local const should not false-positive: {kotlin_violations:?}"
    );

    let web_scoped = make_added_file_diff(
        "app/apps/web/src/components/scoped-card.tsx",
        concat!(
            "function helper() {\n",
            "  const pad = \"17px\";\n",
            "  return pad;\n",
            "}\n",
            "export function Card({ pad }: { pad: string }) {\n",
            "  return <div style={{ padding: pad }}>ok</div>;\n",
            "}\n",
            "const outerPad = \"17px\";\n",
            "export function ShadowedCard(outerPad: string) {\n",
            "  return <div style={{ padding: outerPad }}>ok</div>;\n",
            "}",
        ),
    );
    let web_violations = lint_diff_text(&web_scoped, false);
    assert!(
        !has_rule(&web_violations, WEB_SPACING_RULE_ID),
        "cross-scope or shadowed Web local const should not false-positive: {web_violations:?}"
    );
}

#[test]
fn web_syntax_class_extraction_blocks_large_values_indirect_bindings_and_multiline_rhs() {
    let blocked_cases = [
        (
            "large-direct-p-100",
            "export function Card() {\n  return <div className=\"p-100\">ok</div>;\n}",
        ),
        (
            "indirect-binding-className",
            "const name = \"p-7\";\nexport function Card() {\n  return <div className={name}>ok</div>;\n}",
        ),
        (
            "indirect-binding-cn",
            "const name = \"p-7\";\nexport function Card() {\n  return <div className={cn(\"flex\", name)}>ok</div>;\n}",
        ),
        (
            "transitive-binding",
            "const a = \"gap-11\";\nconst b = a;\nexport function Card() {\n  return <div className={b}>ok</div>;\n}",
        ),
        (
            "template-literal-binding",
            "const pad = \"p-7\";\nexport function Card() {\n  return <div className={`flex ${pad}`}>ok</div>;\n}",
        ),
        (
            "static-object-member",
            "const STYLES = { card: \"p-7\", clean: \"p-4\" };\nexport function Card() {\n  return <div className={STYLES.card}>ok</div>;\n}",
        ),
        (
            "clsx-object-key",
            "export function Card({ active }: { active: boolean }) {\n  return <div className={clsx({ \"p-100\": active, \"p-4\": !active })}>ok</div>;\n}",
        ),
        (
            "cva-variants",
            "export const cardVariants = cva(\"flex\", {\n  variants: { size: { sm: \"p-7\", md: \"p-4\" } },\n});",
        ),
        (
            "custom-classname-prop",
            "export function Card() {\n  return <Panel contentClassName=\"p-100\" />;\n}",
        ),
        (
            "dom-classname-assign",
            "export function apply(el: HTMLElement) {\n  el.className = \"p-100\";\n}",
        ),
        (
            "dom-classlist-add",
            "export function apply(el: HTMLElement) {\n  el.classList.add(\"p-7\");\n}",
        ),
        (
            "standalone-cn-export",
            "export const SHARED_CLASS = cn(\"flex\", \"p-7\");",
        ),
    ];

    for (label, body) in blocked_cases {
        let diff = make_added_file_diff("app/apps/web/src/components/syntax-card.tsx", body);
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, WEB_SPACING_RULE_ID),
            "expected {WEB_SPACING_RULE_ID} for {label}, got: {violations:?}"
        );
    }

    let multiline_binding_rhs = concat!(
        "diff --git a/app/apps/web/src/components/syntax-card.tsx b/app/apps/web/src/components/syntax-card.tsx\n",
        "--- a/app/apps/web/src/components/syntax-card.tsx\n",
        "+++ b/app/apps/web/src/components/syntax-card.tsx\n",
        "@@ -1,5 +1,5 @@\n",
        " const name =\n",
        "-  \"p-4\";\n",
        "+  \"p-7\";\n",
        " export function Card() {\n",
        "   return <div className={name}>ok</div>;\n",
        " }\n",
    );
    let binding_violations = lint_diff_text(multiline_binding_rhs, false);
    assert!(
        binding_violations
            .iter()
            .any(|v| v.rule == WEB_SPACING_RULE_ID && v.line == 2),
        "expected line 2 violation for multiline binding RHS diff, got: {binding_violations:?}"
    );

    let multiline_cn_rhs = concat!(
        "diff --git a/app/apps/web/src/components/syntax-card.tsx b/app/apps/web/src/components/syntax-card.tsx\n",
        "--- a/app/apps/web/src/components/syntax-card.tsx\n",
        "+++ b/app/apps/web/src/components/syntax-card.tsx\n",
        "@@ -1,8 +1,8 @@\n",
        " export function Card() {\n",
        "   return (\n",
        "     <div\n",
        "       className={cn(\n",
        "         \"flex\",\n",
        "-        \"p-4\",\n",
        "+        \"p-100\",\n",
        "       )}\n",
        "     />\n",
        "   );\n",
        " }\n",
    );
    let cn_violations = lint_diff_text(multiline_cn_rhs, false);
    assert!(
        cn_violations
            .iter()
            .any(|v| v.rule == WEB_SPACING_RULE_ID && v.line == 6),
        "expected line 6 violation for multiline cn RHS diff, got: {cn_violations:?}"
    );
}

#[test]
fn web_syntax_class_extraction_allows_unused_bindings_non_class_attrs_prose_tokens_and_shadowing() {
    let allowed = make_added_file_diff(
        "app/apps/web/src/components/clean-card.tsx",
        concat!(
            "const unusedName = \"p-7\";\n",
            "const unusedHuge = \"p-100\";\n",
            "const name = \"p-7\";\n",
            "export const LABELS = { padding: \"여백\", pr: \"pr-1040\", badge: \"p-7\", huge: \"p-100\" };\n",
            "function helper() {\n",
            "  const cls = \"p-100\";\n",
            "  return cls;\n",
            "}\n",
            "export function ParamShadowCard({ name }: { name: string }) {\n",
            "  return <div className={name}>p-7 gap-11 p-100</div>;\n",
            "}\n",
            "export const ArrowShadowCard = ({ name }: { name: string }) => <div className={name} />;\n",
            "export function BlockShadowCard(cls: string) {\n",
            "  const name = \"p-4\";\n",
            "  return (\n",
            "    <section\n",
            "      name=\"p-7\"\n",
            "      id=\"pr-1040\"\n",
            "      data-testid=\"p-100\"\n",
            "      href=\"m-11\"\n",
            "      title=\"gap-11\"\n",
            "      className={cn(name, cls, \"p-0 p-0.5 p-1 p-2 p-4 p-[var(--s4u)] p-[한글]\")}\n",
            "      style={{\n",
            "        padding: \"var(--s3u)\",\n",
            "        gap: (opt?.count ?? 0) > 2 ? \"var(--s2u)\" : \"var(--s1u)\",\n",
            "      }}\n",
            "    >\n",
            "      <input name=\"p-7\" placeholder=\"p-100\" />\n",
            "      <p>p-7 gap-11 p-100 pr-1040</p>\n",
            "    </section>\n",
            "  );\n",
            "}\n",
            "export function AsiDomStyle(el: HTMLElement) {\n",
            "  el.style.padding = \"var(--s2u)\"\n",
            "  const count = 12\n",
            "  return count\n",
            "}",
        ),
    );
    let violations = lint_diff_text(&allowed, false);
    assert!(
        !has_rule(&violations, WEB_SPACING_RULE_ID),
        "unexpected {WEB_SPACING_RULE_ID} on clean syntax-extracted web file: {violations:?}"
    );
}

fn web_spacing_violation(source: &str) -> bool {
    let diff = make_added_file_diff("app/apps/web/src/components/token-card.tsx", source);
    has_rule(&lint_diff_text(&diff, false), WEB_SPACING_RULE_ID)
}

#[test]
fn web_spacing_scale_matches_the_token_source() {
    let spec: serde_json::Value =
        serde_json::from_str(include_str!("../../../../design/tokens/spacing.json"))
            .expect("spacing tokens");
    let tokens = spec["tokens"].as_array().expect("token scale");
    for units in 0..=24 {
        let allowed = units == 0 || tokens.iter().any(|token| token["px"] == units * 4);
        let source = format!(r#"export const Card = () => <div className="p-{units}" />;"#);
        assert_eq!(web_spacing_violation(&source), !allowed, "{source}");
    }
}

#[test]
fn inline_spacing_checks_quoted_keys_and_ignores_string_values() {
    for source in [
        r#"export const Card = () => <div style={{ "padding": 17 }} />;"#,
        r#"export const Card = () => <div style={{ color: "red", 'marginTop' : "17px" }} />;"#,
        r#"export const Card = () => <div style={{ "gap": "11px" }} />;"#,
    ] {
        assert!(web_spacing_violation(source), "{source}");
    }
    for source in [
        r#"export const Card = () => <div style={{ "padding": "var(--s1u)" }} />;"#,
        r#"export const Card = () => <div style={{ "padding": 0 }} />;"#,
        r#"export const Card = () => <div style={{ content: "'padding': 17" }} />;"#,
        r#"export const Card = () => <div style={{ content: ok ? "padding" : 17 }} />;"#,
    ] {
        assert!(!web_spacing_violation(source), "{source}");
    }
}

#[test]
fn web_syntax_class_extraction_handles_r2_edge_cases_without_panics_or_false_positives() {
    let blocked_cases = [
        (
            "multiline-template-const",
            "const cls = `\n  flex\n  p-7\n`;\nexport const C = () => <div className={cls} />;",
        ),
        (
            "multiline-template-dom-assign",
            "export function apply(el: HTMLElement) {\n  el.className = `\n    flex\n    p-100\n  `\n}",
        ),
        (
            "template-with-semicolon",
            "export function apply(el: HTMLElement) {\n  el.className = `flex; p-7`;\n}",
        ),
        (
            "as-before-ternary",
            "export const C = ({ cond }: { cond: unknown }) => <div className={cond as boolean ? \"p-4\" : \"p-7\"} />;",
        ),
        (
            "as-before-or",
            "export const C = ({ a }: { a: unknown }) => <div className={a as string || \"p-7\"} />;",
        ),
        (
            "satisfies-before-nullish",
            "export const C = ({ a }: { a: string | null }) => <div className={a satisfies string | null ?? \"p-100\"} />;",
        ),
        (
            "as-before-and",
            "export const C = ({ cond }: { cond: unknown }) => <div className={cond as boolean && \"p-7\"} />;",
        ),
        (
            "as-before-plus",
            "export const C = ({ a }: { a: unknown }) => <div className={a as string + \" p-7\"} />;",
        ),
        (
            "ternary-wrapped-with-as",
            "export const C = ({ cond }: { cond: boolean }) => <div className={(cond ? \"p-4\" : \"p-7\") as string} />;",
        ),
        (
            "comma-separated-var-decl-second-bad",
            "const a = \"p-4\", b = \"p-7\";\nexport const C = () => <div className={b} />;",
        ),
        (
            "generic-jsx-with-braced-type-arg",
            "export const C = () => <List<{ id: string }> className=\"p-7\" />;",
        ),
        (
            "generic-jsx-multi-type-args",
            "export const C = () => <Table<string, number> className=\"p-7\" />;",
        ),
        (
            "generic-jsx-nested-multi-type-args",
            "export const C = () => <Table<Map<string, number>, Array<string>> className=\"p-7\" />;",
        ),
        (
            "generic-jsx-fn-type-arg",
            "export const C = () => <Table<(a: string) => void, number> className=\"p-100\" />;",
        ),
        (
            "generic-jsx-multi-type-args-multiline",
            "export const C = () => (\n  <Table<string, number>\n    rows={[]}\n    className=\"p-7\"\n  />\n);",
        ),
    ];

    for (label, body) in blocked_cases {
        let diff = make_added_file_diff("app/apps/web/src/components/r2-edge.tsx", body);
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, WEB_SPACING_RULE_ID),
            "expected {WEB_SPACING_RULE_ID} for {label}, got: {violations:?}"
        );
    }

    let allowed = make_added_file_diff(
        "app/apps/web/src/components/r2-clean.tsx",
        concat!(
            "const name = \"p-7\";\n",
            "const pad = \"17px\";\n",
            "const a = \"p-7\", b = \"p-4\";\n",
            "export const CleanSecond = () => <div className={b} />;\n",
            "export const ArrowReturnTypeClass = ({ name }: { name: string }): JSX.Element => <div className={name} />;\n",
            "export const ArrowReturnTypeStyle = ({ pad }: { pad: string }): React.ReactNode => {\n",
            "  return <div style={{ padding: pad }} />;\n",
            "};\n",
            "export function DestructTyped({ className: name }: { className?: string }) {\n",
            "  return <div />;\n",
            "}\n",
            "export function DestructUntyped({ className: name }) {\n",
            "  return <div />;\n",
            "}\n",
            "export const DestructArrow = ({ className: name }): JSX.Element => <div />;\n",
            "export function DestructVar(props: { className?: string }) {\n",
            "  const { className: name } = props;\n",
            "  return <div />;\n",
            "}\n",
            "export const typedObj: { className: typeof name } = { className: \"p-4\" };\n",
            "export const GenericMultiClean = () => <Table<string, number> className=\"p-4\" />;\n",
            "const emptyObj = ;\n",
            "const arr = [1];\n",
            "export const MalformedSafe = () => <div className={emptyObj.card}>{arr}</div>;\n",
            "export const UnmatchedBracketSafe = () => <div className={x]} />;\n",
        ),
    );
    let allowed_violations = lint_diff_text(&allowed, false);
    assert!(
        !has_rule(&allowed_violations, WEB_SPACING_RULE_ID),
        "unexpected {WEB_SPACING_RULE_ID} on r2 clean cases: {allowed_violations:?}"
    );
}

#[test]
fn web_syntax_class_extraction_survives_empty_rhs_and_unclosed_index_inputs() {
    let panicky_inputs = [
        ("empty-rhs-eof", "const map ="),
        ("empty-rhs-eof-newline", "const map =\n"),
        (
            "empty-rhs-then-use",
            "const map =\nexport const C = () => <div className={map.card} />;",
        ),
        (
            "unclosed-index-eof",
            "const map = { a: \"p-7\" };\nexport const C = () => <div className={map[",
        ),
        (
            "unclosed-index-in-jsx",
            "const map = { a: \"p-4\" };\nexport const C = () => <div className={map[key} />;",
        ),
        (
            "unclosed-index-multiline",
            "const map = { a: \"p-4\" };\nexport const C = () => (\n  <div\n    className={map[\n      key\n    }\n  />\n);",
        ),
        (
            "leading-bracket-then-index",
            "[\nexport const C = () => <div className={x[0]} />;",
        ),
        (
            "multiline-empty-rhs-class",
            "export const C = () => (\n  <div\n    className={\n",
        ),
    ];
    for (label, body) in panicky_inputs {
        let diff = make_added_file_diff("app/apps/web/src/components/r2-panic.tsx", body);
        let violations = lint_diff_text(&diff, false);
        assert!(
            !has_rule(&violations, WEB_SPACING_RULE_ID),
            "unexpected {WEB_SPACING_RULE_ID} for {label}: {violations:?}"
        );
    }
}
