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
fn web_blocks_arbitrary_spacing_and_inline_static_spacing_while_allowing_closed_exceptions() {
    let bad_tailwind = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        "export function SampleCard() {\n  return <div className=\"p-[17px] gap-[11px]\">ok</div>;\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_tailwind, false),
        WEB_SPACING_RULE_ID
    ));

    let bad_variant = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        "export function SampleCard() {\n  return <div className=\"sm:-mt-[10px]\">ok</div>;\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_variant, false),
        WEB_SPACING_RULE_ID
    ));

    let bad_inline_num = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        "export function SampleCard() {\n  return <div style={{ padding: 12 }}>ok</div>;\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_inline_num, false),
        WEB_SPACING_RULE_ID
    ));

    let bad_inline_str = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        "export function SampleCard() {\n  return <div style={{ gap: \"10px\" }}>ok</div>;\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_inline_str, false),
        WEB_SPACING_RULE_ID
    ));

    let allowed = make_added_file_diff(
        "app/apps/web/src/components/sample-card.tsx",
        concat!(
            "export function SampleCard({ indent }: { indent: number }) {\n",
            "  return (\n",
            "    <div\n",
            "      className=\"p-[var(--s4u)] gap-[var(--s2u)] p-[0px] pb-[max(1rem,env(safe-area-inset-bottom))] rounded-[12px]\"\n",
            "      style={{ padding: \"var(--s3u)\", marginTop: 0, paddingLeft: indent, paddingBottom: \"env(safe-area-inset-bottom)\" }}\n",
            "    >\n",
            "      ok\n",
            "    </div>\n",
            "  );\n",
            "}",
        ),
    );
    assert!(
        !has_rule(&lint_diff_text(&allowed, false), WEB_SPACING_RULE_ID),
        "unexpected violation: {:?}",
        lint_diff_text(&allowed, false)
    );
}

#[test]
fn android_blocks_direct_dp_spacing_while_allowing_closed_exceptions() {
    let bad_padding = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        "fun Sample() {\n    Box(modifier = Modifier.padding(12.dp))\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_padding, false),
        ANDROID_SPACING_RULE_ID
    ));

    let bad_multiline_padding = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        "fun Sample() {\n    Box(\n        modifier = Modifier.padding(\n            horizontal = 16.dp,\n            vertical = 8.dp,\n        ),\n    )\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_multiline_padding, false),
        ANDROID_SPACING_RULE_ID
    ));

    let bad_spaced_by = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        "fun Sample() {\n    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {}\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_spaced_by, false),
        ANDROID_SPACING_RULE_ID
    ));

    let bad_spacer = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        "fun Sample() {\n    Spacer(Modifier.height(10.dp))\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_spacer, false),
        ANDROID_SPACING_RULE_ID
    ));

    let allowed = make_added_file_diff(
        "mobile/android/feature/home/src/main/kotlin/SampleScreen.kt",
        concat!(
            "fun Sample() {\n",
            "    val shape = RoundedCornerShape(12.dp)\n",
            "    val border = BorderStroke(1.dp, Color.Black)\n",
            "    Icon(modifier = Modifier.size(18.dp))\n",
            "    Box(\n",
            "        modifier = Modifier\n",
            "            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)\n",
            "            .windowInsetsPadding(WindowInsets.statusBars)\n",
            "            .padding(0.dp)\n",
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
fn ios_blocks_direct_spacing_while_allowing_closed_exceptions() {
    let bad_padding = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
        "struct SampleView: View {\n    var body: some View {\n        Text(\"ok\").padding(12)\n    }\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_padding, false),
        IOS_SPACING_RULE_ID
    ));

    let bad_edge_padding = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
        "struct SampleView: View {\n    var body: some View {\n        Text(\"ok\").padding(.horizontal, 16)\n    }\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_edge_padding, false),
        IOS_SPACING_RULE_ID
    ));

    let bad_vstack_spacing = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
        "struct SampleView: View {\n    var body: some View {\n        VStack(spacing: 8) {\n            Text(\"ok\")\n        }\n    }\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_vstack_spacing, false),
        IOS_SPACING_RULE_ID
    ));

    let allowed = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowFeatures/SampleView.swift",
        concat!(
            "struct SampleView: View {\n",
            "    var body: some View {\n",
            "        GeometryReader { proxy in\n",
            "            VStack(spacing: AgentFlowSpace.u2) {\n",
            "                Image(systemName: \"star\").frame(width: 16, height: 16)\n",
            "                RoundedRectangle(cornerRadius: 12).strokeBorder(Color.gray, lineWidth: 1)\n",
            "                Text(\"ok\")\n",
            "                    .padding(0)\n",
            "                    .padding(.horizontal, AgentFlowSpace.u4)\n",
            "                    .padding(.top, proxy.safeAreaInsets.top)\n",
            "                    .frame(minWidth: 44, minHeight: 44)\n",
            "            }\n",
            "            .safeAreaInset(edge: .bottom, spacing: 0) {\n",
            "                Color.clear\n",
            "            }\n",
            "        }\n",
            "    }\n",
            "}",
        ),
    );
    assert!(
        !has_rule(&lint_diff_text(&allowed, false), IOS_SPACING_RULE_ID),
        "unexpected violation: {:?}",
        lint_diff_text(&allowed, false)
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
}
