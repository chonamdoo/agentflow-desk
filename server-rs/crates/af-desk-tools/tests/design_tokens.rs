#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use af_desk_tools::design_tokens::{
    ANDROID_TOKENS_OUT_REL, ANDROID_WIRING_REL, COLORS_SOURCE_REL, CheckOptions,
    GPUI_TOKENS_OUT_REL, GPUI_WIRING_REL, IOS_TOKENS_OUT_REL, IOS_WIRING_REL,
    PRIMITIVES_SOURCE_REL, TokenDriftKind, TokenTarget, WEB_TOKENS_OUT_REL, WEB_WIRING_REL,
    check_design_tokens, load_bundle, render_all, write_design_tokens,
};
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .ancestors()
        .nth(3)
        .expect("repo root")
        .to_path_buf()
}

fn bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_af-desk-tools"))
}

fn seed_sources(src_root: &Path, dst_root: &Path) -> (String, String) {
    let colors_raw = fs::read_to_string(src_root.join(COLORS_SOURCE_REL)).expect("read colors");
    let primitives_raw =
        fs::read_to_string(src_root.join(PRIMITIVES_SOURCE_REL)).expect("read primitives");

    for (rel, content) in [
        (COLORS_SOURCE_REL, &colors_raw),
        (PRIMITIVES_SOURCE_REL, &primitives_raw),
    ] {
        let target = dst_root.join(rel);
        fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
        fs::write(target, content).expect("write source");
    }
    (colors_raw, primitives_raw)
}

fn assert_only_matching_lines_changed(
    before: &str,
    after: &str,
    expected_needle: &str,
    label: &str,
) {
    let before_lines: Vec<&str> = before.lines().collect();
    let after_lines: Vec<&str> = after.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "{label}: line count changed ({} -> {})",
        before_lines.len(),
        after_lines.len()
    );
    let mut changed = 0usize;
    for (idx, (b, a)) in before_lines.iter().zip(after_lines.iter()).enumerate() {
        if b != a {
            assert!(
                a.contains(expected_needle),
                "{label}: unexpected diff on unrelated line {}: before={b:?} after={a:?}",
                idx + 1
            );
            changed += 1;
        }
    }
    assert!(
        changed >= 1,
        "{label}: expected at least 1 changed line containing {expected_needle:?}"
    );
}

#[test]
fn live_repo_design_tokens_match_source_of_truth() {
    let root = repo_root();
    let bundle = load_bundle(
        &root.join(COLORS_SOURCE_REL),
        &root.join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load live design token bundle");
    assert_eq!(bundle.colors.tokens.len(), 44);
    assert_eq!(bundle.primitives.radii.len(), 7);
    assert_eq!(bundle.primitives.typography.len(), 9);
    assert_eq!(bundle.primitives.borders.len(), 3);
    assert_eq!(bundle.primitives.durations.len(), 6);
    assert_eq!(bundle.primitives.opacity.len(), 5);
    assert_eq!(bundle.primitives.component_sizes.len(), 15);

    let drift = check_design_tokens(&root, &bundle, &[TokenTarget::Web], CheckOptions::default())
        .expect("check live design tokens");
    assert!(
        drift.is_empty(),
        "live design token drift detected: {drift:?}"
    );

    let output = Command::new(bin_path())
        .args(["gen-design-tokens", "--check", "--repo-root"])
        .arg(&root)
        .output()
        .expect("run gen-design-tokens --check");
    assert!(
        output.status.success(),
        "expected rc=0, got {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("gen-design-tokens: OK") && stdout.contains("44 colors"),
        "unexpected stdout: {stdout}"
    );
}

#[test]
fn color_token_single_injection_propagates_to_all_four_platforms_and_preserves_unrelated_surfaces()
{
    let tmp = TempDir::new().expect("tempdir");
    let root = repo_root();
    let (colors_raw, _) = seed_sources(&root, tmp.path());

    let unrelated_path = tmp
        .path()
        .join("app/apps/web/src/styles/unrelated-screen.css");
    fs::create_dir_all(unrelated_path.parent().expect("parent")).expect("mkdir");
    let unrelated_before = ".unrelated-surface { color: var(--fg); border-radius: var(--r-md); }\n";
    fs::write(&unrelated_path, unrelated_before).expect("write unrelated screen");

    let write_initial = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--write",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("initial write");
    assert!(write_initial.status.success());

    let before_web = fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web");
    let before_gpui = fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui");
    let before_android =
        fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android");
    let before_ios = fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios");

    let mut mutated_json: serde_json::Value =
        serde_json::from_str(&colors_raw).expect("parse colors json");
    let running_entry = mutated_json["tokens"]
        .as_array_mut()
        .expect("tokens array")
        .iter_mut()
        .find(|t| t["id"].as_str() == Some("running"))
        .expect("running token");
    running_entry["dark"] = serde_json::json!({
        "web": "oklch(0.74 0.155 242)",
        "gpui": "#72d2eb",
        "android": "#72D2EB",
        "ios": "#72D2EB"
    });
    let mutated_colors = serde_json::to_string_pretty(&mutated_json).expect("serialize colors");
    assert_ne!(mutated_colors, colors_raw, "color mutation must apply");
    fs::write(tmp.path().join(COLORS_SOURCE_REL), &mutated_colors).expect("write mutated colors");

    let check_drifted = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--check",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("check drifted");
    assert_eq!(check_drifted.status.code(), Some(1));
    let drift_stderr = String::from_utf8_lossy(&check_drifted.stderr);
    for rel in [
        WEB_TOKENS_OUT_REL,
        GPUI_TOKENS_OUT_REL,
        ANDROID_TOKENS_OUT_REL,
        IOS_TOKENS_OUT_REL,
    ] {
        assert!(
            drift_stderr.contains(rel),
            "expected drift stderr to name {rel}, got:\n{drift_stderr}"
        );
    }

    let write_updated = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--write",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("updated write");
    assert!(write_updated.status.success());

    let after_web = fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web");
    let after_gpui = fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui");
    let after_android =
        fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android");
    let after_ios = fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios");

    assert_only_matching_lines_changed(
        &before_web,
        &after_web,
        "--running: oklch(0.74 0.155 242);",
        "web color",
    );
    assert_only_matching_lines_changed(
        &before_gpui,
        &after_gpui,
        "running: 0x72d2eb,",
        "gpui color",
    );
    assert_only_matching_lines_changed(
        &before_android,
        &after_android,
        "val running = Color(0xFF72D2EB)",
        "android color",
    );
    assert_only_matching_lines_changed(
        &before_ios,
        &after_ios,
        "static let running = Color(red: 114.0 / 255.0, green: 210.0 / 255.0, blue: 235.0 / 255.0)",
        "ios color",
    );

    let unrelated_after = fs::read_to_string(&unrelated_path).expect("read unrelated");
    assert_eq!(unrelated_after, unrelated_before);

    let check_after = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--check",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("post-write check");
    assert!(check_after.status.success());
}

#[test]
fn size_token_single_injection_propagates_to_all_four_platforms_and_preserves_unrelated_surfaces() {
    let tmp = TempDir::new().expect("tempdir");
    let root = repo_root();
    let (_, primitives_raw) = seed_sources(&root, tmp.path());

    let unrelated_path = tmp
        .path()
        .join("app/apps/web/src/styles/unrelated-card.css");
    fs::create_dir_all(unrelated_path.parent().expect("parent")).expect("mkdir");
    let unrelated_before = ".unrelated-card { background: var(--s1); padding: var(--s3u); }\n";
    fs::write(&unrelated_path, unrelated_before).expect("write unrelated card");

    let write_initial = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--write",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("initial write");
    assert!(write_initial.status.success());

    let before_web = fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web");
    let before_gpui = fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui");
    let before_android =
        fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android");
    let before_ios = fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios");

    let mutated_primitives = primitives_raw.replace(
        "\"id\": \"control_md\",\n      \"symbols\": { \"css\": \"--sz-control-md\", \"rust\": \"CONTROL_MD\", \"kotlin\": \"controlMd\", \"swift\": \"controlMd\" },\n      \"values\": { \"web\": 36, \"gpui\": 36, \"android\": 48, \"ios\": 44 }",
        "\"id\": \"control_md\",\n      \"symbols\": { \"css\": \"--sz-control-md\", \"rust\": \"CONTROL_MD\", \"kotlin\": \"controlMd\", \"swift\": \"controlMd\" },\n      \"values\": { \"web\": 38, \"gpui\": 38, \"android\": 50, \"ios\": 46 }",
    );
    assert_ne!(
        mutated_primitives, primitives_raw,
        "size token mutation must apply"
    );
    fs::write(tmp.path().join(PRIMITIVES_SOURCE_REL), &mutated_primitives)
        .expect("write mutated primitives");

    let check_drifted = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--check",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("check drifted");
    assert_eq!(check_drifted.status.code(), Some(1));

    let write_updated = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--write",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("updated write");
    assert!(write_updated.status.success());

    let after_web = fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web");
    let after_gpui = fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui");
    let after_android =
        fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android");
    let after_ios = fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios");

    assert_only_matching_lines_changed(
        &before_web,
        &after_web,
        "--sz-control-md: 38px;",
        "web size",
    );
    assert_only_matching_lines_changed(
        &before_gpui,
        &after_gpui,
        "pub const CONTROL_MD: f32 = 38.0;",
        "gpui size",
    );
    assert_only_matching_lines_changed(
        &before_android,
        &after_android,
        "val controlMd = 50.dp",
        "android size",
    );
    assert_only_matching_lines_changed(
        &before_ios,
        &after_ios,
        "static let controlMd: CGFloat = 46",
        "ios size",
    );

    let unrelated_after = fs::read_to_string(&unrelated_path).expect("read unrelated");
    assert_eq!(unrelated_after, unrelated_before);

    let check_after = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--check",
            "--targets",
            "all",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("post-write check");
    assert!(check_after.status.success());
}

#[test]
fn manual_override_in_platform_wiring_fails_check_and_disable_to_fail_proves_guard() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    seed_sources(&root, tmp.path());
    let bundle = load_bundle(
        &tmp.path().join(COLORS_SOURCE_REL),
        &tmp.path().join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle");
    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("write all");

    let web_wiring = tmp.path().join(WEB_WIRING_REL);
    fs::create_dir_all(web_wiring.parent().expect("parent")).expect("mkdir");
    fs::write(
        &web_wiring,
        "@import \"./styles/generated-tokens.css\";\n:root {\n  --running: oklch(0.5 0.1 240);\n}\n",
    )
    .expect("write web wiring");

    let gpui_wiring = tmp.path().join(GPUI_WIRING_REL);
    fs::create_dir_all(gpui_wiring.parent().expect("parent")).expect("mkdir");
    fs::write(
        &gpui_wiring,
        "#[path = \"generated_tokens.rs\"]\nmod generated_tokens;\npub mod radius {\n    pub const MD: f32 = 9.0;\n}\n",
    )
    .expect("write gpui wiring");

    let android_wiring = tmp.path().join(ANDROID_WIRING_REL);
    fs::create_dir_all(android_wiring.parent().expect("parent")).expect("mkdir");
    fs::write(
        &android_wiring,
        "object AgentFlowRadius {\n    val xs = 6.dp\n    val sm = GeneratedAgentFlowRadius.sm\n}\n",
    )
    .expect("write android wiring");

    let ios_wiring = tmp.path().join(IOS_WIRING_REL);
    fs::create_dir_all(ios_wiring.parent().expect("parent")).expect("mkdir");
    fs::write(
        &ios_wiring,
        "public enum AgentFlowRadius {\n    public static let xs: CGFloat = 8\n    public static let sm: CGFloat = GeneratedAgentFlowRadius.sm\n}\n",
    )
    .expect("write ios wiring");

    let enabled_drift = check_design_tokens(
        tmp.path(),
        &bundle,
        &TokenTarget::ALL,
        CheckOptions {
            strict_wiring: true,
            check_wiring: true,
        },
    )
    .expect("check with wiring guard enabled");

    for rel in [
        WEB_WIRING_REL,
        GPUI_WIRING_REL,
        ANDROID_WIRING_REL,
        IOS_WIRING_REL,
    ] {
        assert!(
            enabled_drift
                .iter()
                .any(|d| d.path == rel && d.kind == TokenDriftKind::WiringDrift),
            "expected WiringDrift for {rel}, got: {enabled_drift:?}"
        );
    }

    let disabled_drift = check_design_tokens(
        tmp.path(),
        &bundle,
        &TokenTarget::ALL,
        CheckOptions {
            strict_wiring: true,
            check_wiring: false,
        },
    )
    .expect("check with wiring guard disabled");
    assert!(
        disabled_drift.is_empty(),
        "disable-to-fail control failed: disabling check_wiring should yield 0 drifts, got: {disabled_drift:?}"
    );
}

#[test]
fn generated_outputs_are_deterministic_and_rust_output_passes_rustfmt() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    let bundle = load_bundle(
        &root.join(COLORS_SOURCE_REL),
        &root.join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle");

    let count = write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("first write");
    assert_eq!(count, 4);
    let snapshot = render_all(&bundle).expect("render all");

    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("second write");
    for (rel, expected) in &snapshot {
        let actual = fs::read_to_string(tmp.path().join(rel)).expect("read generated");
        assert_eq!(&actual, expected);
    }

    let gpui_file = tmp.path().join(GPUI_TOKENS_OUT_REL);
    let fmt = Command::new("rustfmt")
        .args(["--edition", "2024", "--check"])
        .arg(&gpui_file)
        .output()
        .expect("run rustfmt --check on generated_tokens.rs");
    assert!(
        fmt.status.success(),
        "generated_tokens.rs failed rustfmt --edition 2024 --check:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&fmt.stdout),
        String::from_utf8_lossy(&fmt.stderr)
    );

    fs::remove_file(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("remove ios output");
    let missing_drift = check_design_tokens(
        tmp.path(),
        &bundle,
        &TokenTarget::ALL,
        CheckOptions {
            strict_wiring: false,
            check_wiring: false,
        },
    )
    .expect("check missing");
    assert_eq!(missing_drift.len(), 1);
    assert_eq!(missing_drift[0].path, IOS_TOKENS_OUT_REL);
    assert_eq!(missing_drift[0].kind, TokenDriftKind::Missing);
}

#[test]
fn invalid_specs_and_cli_flags_fail_closed() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    let (colors_raw, primitives_raw) = seed_sources(&root, tmp.path());

    let bad_colors_path = tmp.path().join("bad-colors.json");
    let bad_primitives_path = tmp.path().join("bad-primitives.json");

    fs::write(
        &bad_colors_path,
        colors_raw.replace("agentflow.design.colors.v1", "agentflow.design.colors.v99"),
    )
    .expect("write bad schema");
    assert!(
        load_bundle(&bad_colors_path, &tmp.path().join(PRIMITIVES_SOURCE_REL))
            .expect_err("bad schema must fail")
            .contains("unsupported colors schema")
    );

    let mut bad_hex_json: serde_json::Value =
        serde_json::from_str(&colors_raw).expect("parse colors json");
    let bg_light_gpui = bad_hex_json
        .get_mut("tokens")
        .and_then(serde_json::Value::as_array_mut)
        .and_then(|tokens| {
            tokens
                .iter_mut()
                .find(|entry| entry.get("id").and_then(serde_json::Value::as_str) == Some("bg"))
        })
        .and_then(|entry| entry.get_mut("light"))
        .and_then(|light| light.get_mut("gpui"))
        .expect("bg light.gpui field");
    *bg_light_gpui = serde_json::Value::String("not-a-hex".to_string());
    fs::write(
        &bad_colors_path,
        serde_json::to_string_pretty(&bad_hex_json).expect("serialize bad hex json"),
    )
    .expect("write bad hex");
    assert!(
        load_bundle(&bad_colors_path, &tmp.path().join(PRIMITIVES_SOURCE_REL))
            .expect_err("bad hex must fail")
            .contains("light.gpui")
    );

    fs::write(
        &bad_primitives_path,
        primitives_raw.replace("\"value\": 0.36,", "\"value\": 1.5,"),
    )
    .expect("write bad opacity");
    assert!(
        load_bundle(&tmp.path().join(COLORS_SOURCE_REL), &bad_primitives_path)
            .expect_err("out-of-range opacity must fail")
            .contains("must be finite in (0.0, 1.0]")
    );

    let missing_mode = Command::new(bin_path())
        .args(["gen-design-tokens", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("missing mode");
    assert_eq!(missing_mode.status.code(), Some(2));

    let bad_target = Command::new(bin_path())
        .args([
            "gen-design-tokens",
            "--check",
            "--targets",
            "unknown",
            "--repo-root",
        ])
        .arg(tmp.path())
        .output()
        .expect("bad target");
    assert_eq!(bad_target.status.code(), Some(2));
}

fn build_valid_gpui_wiring(bundle: &af_desk_tools::design_tokens::DesignTokensBundle) -> String {
    let mut out = String::from("#[path = \"generated_tokens.rs\"]\nmod generated_tokens;\n\n");
    out.push_str("pub mod radius {\n    pub use super::generated_tokens::radius::*;\n    pub const MD_CARD: f32 = 10.0;\n}\n");
    out.push_str("pub mod border {\n    pub use super::generated_tokens::border::*;\n}\n");
    out.push_str("pub mod type_scale {\n    pub use super::generated_tokens::type_scale::*;\n}\n");
    out.push_str("pub mod duration {\n    pub use super::generated_tokens::duration::*;\n}\n");
    out.push_str("pub mod motion {\n    pub use super::generated_tokens::motion::*;\n}\n");
    out.push_str("pub mod opacity {\n    pub use super::generated_tokens::opacity::*;\n}\n");
    out.push_str(
        "pub mod component_size {\n    pub use super::generated_tokens::component_size::*;\n}\n",
    );
    for (name, gen_ref) in [("DARK_PALETTE", "DARK"), ("LIGHT_PALETTE", "LIGHT")] {
        out.push_str(&format!(
            "pub const {name}: ThemePalette = ThemePalette {{\n"
        ));
        for token in bundle.colors.tokens.iter().filter(|t| t.group != "agent") {
            let sym = &token.symbols.rust;
            out.push_str(&format!(
                "    {sym}: generated_tokens::palette::{gen_ref}.{sym},\n"
            ));
        }
        out.push_str(&format!(
            "    ansi_16: generated_tokens::palette::{gen_ref}.ansi,\n"
        ));
        out.push_str(&format!(
            "    agents: generated_tokens::palette::{gen_ref}.agents,\n}};\n"
        ));
    }
    out
}

fn build_valid_android_wiring(bundle: &af_desk_tools::design_tokens::DesignTokensBundle) -> String {
    let mut out = String::new();
    out.push_str("object AgentFlowRadius {\n");
    for token in &bundle.primitives.radii {
        let s = &token.symbols.kotlin;
        out.push_str(&format!("    val {s} = GeneratedAgentFlowRadius.{s}\n"));
    }
    out.push_str("}\nobject AgentFlowBorder {\n");
    for token in &bundle.primitives.borders {
        let s = &token.symbols.kotlin;
        out.push_str(&format!("    val {s} = GeneratedAgentFlowBorder.{s}\n"));
    }
    out.push_str("}\nobject AgentFlowDuration {\n");
    for token in bundle.primitives.mobile_durations() {
        let s = &token.symbols.kotlin;
        out.push_str(&format!(
            "    const val {s} = GeneratedAgentFlowDuration.{s}\n"
        ));
    }
    out.push_str("}\nobject AgentFlowMotion {\n");
    let ps = &bundle.primitives.motion.press_scale.symbols.kotlin;
    out.push_str(&format!(
        "    const val PRESS_SCALE = GeneratedAgentFlowMotion.{ps}\n"
    ));
    out.push_str("}\nobject AgentFlowOpacity {\n");
    for token in &bundle.primitives.opacity {
        let s = &token.symbols.kotlin;
        out.push_str(&format!(
            "    const val {s} = GeneratedAgentFlowOpacity.{s}\n"
        ));
    }
    out.push_str("}\nobject AgentFlowComponentSize {\n");
    for token in bundle.primitives.mobile_component_sizes() {
        let s = &token.symbols.kotlin;
        out.push_str(&format!(
            "    val {s} = GeneratedAgentFlowComponentSize.{s}\n"
        ));
    }
    out.push_str("}\nobject AgentFlowTypeScale {\n");
    for token in bundle.primitives.mobile_typography() {
        let s = &token.symbols.kotlin;
        out.push_str(&format!(
            "    val {s}Size = GeneratedAgentFlowTypeScale.{s}Size\n    val {s}LineHeight = GeneratedAgentFlowTypeScale.{s}LineHeight\n"
        ));
    }
    out.push_str("}\nprivate val AgentFlowTypography = Typography(\n");
    for (sym, role) in [
        ("hero", "displayLarge"),
        ("display", "displaySmall"),
        ("h2", "headlineSmall"),
        ("title", "titleMedium"),
        ("body", "bodyLarge"),
        ("ui", "labelLarge"),
        ("xs2", "labelMedium"),
        ("xs3", "labelSmall"),
    ] {
        out.push_str(&format!(
            "    {role} = TextStyle(fontSize = GeneratedAgentFlowTypeScale.{sym}Size, lineHeight = GeneratedAgentFlowTypeScale.{sym}LineHeight, letterSpacing = (-0.3).sp),\n"
        ));
    }
    out.push_str(")\n");
    for (name, gen_ref) in [
        ("AgentFlowDarkColors", "GeneratedAgentFlowDarkColors"),
        ("AgentFlowLightColors", "GeneratedAgentFlowLightColors"),
    ] {
        out.push_str(&format!("val {name} = AgentFlowColors(\n"));
        for token in &bundle.colors.tokens {
            let s = &token.symbols.kotlin;
            out.push_str(&format!("    {s} = {gen_ref}.{s},\n"));
        }
        out.push_str(")\n");
    }
    out
}

fn build_valid_ios_wiring(bundle: &af_desk_tools::design_tokens::DesignTokensBundle) -> String {
    let mut out = String::new();
    out.push_str("public enum AgentFlowRadius {\n");
    for token in &bundle.primitives.radii {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: CGFloat = GeneratedAgentFlowRadius.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowBorder {\n");
    for token in &bundle.primitives.borders {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: CGFloat = GeneratedAgentFlowBorder.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowDuration {\n");
    for token in bundle.primitives.mobile_durations() {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: TimeInterval = GeneratedAgentFlowDuration.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowMotion {\n");
    let ps = &bundle.primitives.motion.press_scale.symbols.swift;
    out.push_str(&format!(
        "    public static let {ps}: CGFloat = GeneratedAgentFlowMotion.{ps}\n"
    ));
    out.push_str("}\npublic enum AgentFlowOpacity {\n");
    for token in &bundle.primitives.opacity {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: Double = GeneratedAgentFlowOpacity.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowComponentSize {\n");
    for token in bundle.primitives.mobile_component_sizes() {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: CGFloat = GeneratedAgentFlowComponentSize.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowTypeSize {\n");
    for token in bundle.primitives.mobile_typography() {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s}: CGFloat = GeneratedAgentFlowTypeSize.{s}\n"
        ));
    }
    out.push_str("}\npublic enum AgentFlowFont {\n");
    for token in bundle.primitives.mobile_typography() {
        let s = &token.symbols.swift;
        out.push_str(&format!(
            "    public static let {s} = Font.system(size: GeneratedAgentFlowTypeSize.{s}, weight: .regular)\n"
        ));
    }
    out.push_str("}\n");
    for (name, gen_ref) in [
        ("dark", "GeneratedAgentFlowDarkColors"),
        ("light", "GeneratedAgentFlowLightColors"),
    ] {
        out.push_str(&format!("public static let {name} = AgentFlowPalette(\n"));
        for token in bundle.colors.tokens.iter().filter(|t| t.group != "agent") {
            let s = &token.symbols.swift;
            out.push_str(&format!("    {s}: {gen_ref}.{s},\n"));
        }
        let agent_refs: Vec<String> = bundle
            .colors
            .tokens
            .iter()
            .filter(|t| t.group == "agent")
            .map(|t| format!("{gen_ref}.{}", t.symbols.swift))
            .collect();
        out.push_str(&format!("    agents: [{}]\n)\n", agent_refs.join(", ")));
    }
    out
}

#[test]
fn strict_wiring_accepts_complete_delegation_and_md_card_and_rejects_color_or_size_overrides() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    seed_sources(&root, tmp.path());
    let bundle = load_bundle(
        &tmp.path().join(COLORS_SOURCE_REL),
        &tmp.path().join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle");
    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("write all");

    let valid_web = "@import \"./styles/generated-tokens.css\";\n.app { color: var(--fg); }\n";
    let valid_gpui = build_valid_gpui_wiring(&bundle);
    let valid_android = build_valid_android_wiring(&bundle);
    let valid_ios = build_valid_ios_wiring(&bundle);

    for (rel, body) in [
        (WEB_WIRING_REL, valid_web),
        (GPUI_WIRING_REL, valid_gpui.as_str()),
        (ANDROID_WIRING_REL, valid_android.as_str()),
        (IOS_WIRING_REL, valid_ios.as_str()),
    ] {
        let p = tmp.path().join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, body).expect("write wiring");
    }

    let strict_opts = CheckOptions {
        strict_wiring: true,
        check_wiring: true,
    };
    let clean = check_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL, strict_opts)
        .expect("strict check on complete wiring");
    assert!(
        clean.is_empty(),
        "complete 4-platform wiring (including GPUI MD_CARD) must pass strict wiring: {clean:?}"
    );

    fs::write(
        tmp.path().join(WEB_WIRING_REL),
        format!("{valid_web}:root {{ --running: oklch(0.5 0.1 240); }}\n"),
    )
    .expect("override web color");
    fs::write(
        tmp.path().join(GPUI_WIRING_REL),
        valid_gpui.replacen(
            "running: generated_tokens::palette::DARK.running,",
            "running: 0x3cb2f9,",
            1,
        ),
    )
    .expect("override gpui color");
    fs::write(
        tmp.path().join(ANDROID_WIRING_REL),
        valid_android.replacen(
            "running = GeneratedAgentFlowDarkColors.running,",
            "running = Color(0xFF70CFE8),",
            1,
        ),
    )
    .expect("override android color");
    fs::write(
        tmp.path().join(IOS_WIRING_REL),
        valid_ios.replacen(
            "running: GeneratedAgentFlowDarkColors.running,",
            "running: Color(red: 0.4, green: 0.8, blue: 0.9),",
            1,
        ),
    )
    .expect("override ios color");

    let color_drift = check_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL, strict_opts)
        .expect("check color override");
    for rel in [
        WEB_WIRING_REL,
        GPUI_WIRING_REL,
        ANDROID_WIRING_REL,
        IOS_WIRING_REL,
    ] {
        assert!(
            color_drift
                .iter()
                .any(|d| d.path == rel && d.kind == TokenDriftKind::WiringDrift),
            "expected color WiringDrift for {rel}, got: {color_drift:?}"
        );
    }

    fs::write(
        tmp.path().join(WEB_WIRING_REL),
        format!("{valid_web}:root {{ --sz-control-md: 34px; }}\n"),
    )
    .expect("override web size");
    fs::write(
        tmp.path().join(GPUI_WIRING_REL),
        valid_gpui.replace(
            "pub use super::generated_tokens::component_size::*;",
            "pub use super::generated_tokens::component_size::*;\n    pub const CONTROL_MD: f32 = 34.0;",
        ),
    )
    .expect("override gpui size");
    fs::write(
        tmp.path().join(ANDROID_WIRING_REL),
        valid_android.replacen(
            "val controlMd = GeneratedAgentFlowComponentSize.controlMd",
            "val controlMd = 48.dp",
            1,
        ),
    )
    .expect("override android size");
    fs::write(
        tmp.path().join(IOS_WIRING_REL),
        valid_ios.replacen(
            "public static let controlMd: CGFloat = GeneratedAgentFlowComponentSize.controlMd",
            "public static let controlMd: CGFloat = 48",
            1,
        ),
    )
    .expect("override ios size");

    let size_drift = check_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL, strict_opts)
        .expect("check size override");
    for rel in [
        WEB_WIRING_REL,
        GPUI_WIRING_REL,
        ANDROID_WIRING_REL,
        IOS_WIRING_REL,
    ] {
        assert!(
            size_drift
                .iter()
                .any(|d| d.path == rel && d.kind == TokenDriftKind::WiringDrift),
            "expected component_size WiringDrift for {rel}, got: {size_drift:?}"
        );
    }
}

#[test]
fn terminal_palette_is_desktop_only_ordered_and_rejects_raw_gpui_ansi() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    let (colors_raw, _) = seed_sources(&root, tmp.path());
    let bundle = load_bundle(
        &tmp.path().join(COLORS_SOURCE_REL),
        &tmp.path().join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle");
    assert_eq!(bundle.colors.terminal.len(), 16);

    let outputs = render_all(&bundle).expect("render all");
    let text_of = |target: TokenTarget| {
        outputs
            .get(target.rel_path())
            .cloned()
            .expect("rendered target")
    };
    let web = text_of(TokenTarget::Web);
    assert!(web.contains("--term-blue:") && web.contains("--term-bright-white:"));
    let gpui = text_of(TokenTarget::Gpui);
    assert!(gpui.contains("pub ansi: [u32; 16],"));
    assert!(!text_of(TokenTarget::Android).contains("termBlue"));
    assert!(!text_of(TokenTarget::Ios).contains("termBlue"));

    let primitives_path = tmp.path().join(PRIMITIVES_SOURCE_REL);
    let bad_path = tmp.path().join("bad-terminal.json");
    let reject = |mutate: &dyn Fn(&mut serde_json::Value), needle: &str| {
        let mut json: serde_json::Value =
            serde_json::from_str(&colors_raw).expect("parse colors json");
        mutate(&mut json);
        fs::write(
            &bad_path,
            serde_json::to_string_pretty(&json).expect("serialize"),
        )
        .expect("write bad terminal");
        let err = load_bundle(&bad_path, &primitives_path).expect_err(needle);
        assert!(err.contains(needle), "expected {needle:?} in {err:?}");
    };
    let terminal = |json: &mut serde_json::Value| -> Vec<serde_json::Value> {
        json.get("terminal")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .expect("terminal array")
    };
    reject(
        &|json| {
            json.as_object_mut().expect("object").remove("terminal");
        },
        "terminal",
    );
    reject(
        &|json| {
            json["terminal"] = serde_json::Value::Array(Vec::new());
        },
        "terminal colors must be",
    );
    reject(
        &|json| {
            let mut entries = terminal(json);
            entries.swap(4, 6);
            json["terminal"] = serde_json::Value::Array(entries);
        },
        "terminal colors must be",
    );
    reject(
        &|json| {
            json["terminal"][4]["css"] = serde_json::Value::String("--term-cyan".to_string());
        },
        "css must be",
    );
    reject(
        &|json| {
            json["terminal"][4]["dark"]["gpui"] =
                serde_json::Value::String("#9dbaff80".to_string());
        },
        "without alpha",
    );

    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("write all");
    let valid_gpui = build_valid_gpui_wiring(&bundle);
    let gpui_path = tmp.path().join(GPUI_WIRING_REL);
    fs::create_dir_all(gpui_path.parent().expect("parent")).expect("mkdir");
    let opts = CheckOptions {
        strict_wiring: true,
        check_wiring: true,
    };
    fs::write(&gpui_path, &valid_gpui).expect("write gpui wiring");
    let clean = check_design_tokens(tmp.path(), &bundle, &[TokenTarget::Gpui], opts)
        .expect("check clean gpui");
    assert!(clean.is_empty(), "delegated ansi_16 must pass: {clean:?}");

    fs::write(
        &gpui_path,
        valid_gpui.replacen(
            "ansi_16: generated_tokens::palette::DARK.ansi,",
            "ansi_16: [0x23272e; 16],",
            1,
        ),
    )
    .expect("override gpui ansi");
    let drift = check_design_tokens(tmp.path(), &bundle, &[TokenTarget::Gpui], opts)
        .expect("check gpui ansi override");
    assert!(
        drift
            .iter()
            .any(|d| d.kind == TokenDriftKind::WiringDrift && d.detail.contains("ansi_16")),
        "raw ansi_16 must be rejected: {drift:?}"
    );
}

#[test]
fn mobile_type_wrappers_and_material_roles_are_checked_independently() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    seed_sources(&root, tmp.path());
    let bundle = load_bundle(
        &tmp.path().join(COLORS_SOURCE_REL),
        &tmp.path().join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle");
    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("write all");
    let android = build_valid_android_wiring(&bundle);
    let ios = build_valid_ios_wiring(&bundle);
    let android_path = tmp.path().join(ANDROID_WIRING_REL);
    let ios_path = tmp.path().join(IOS_WIRING_REL);
    for p in [&android_path, &ios_path] {
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    }
    let opts = CheckOptions {
        strict_wiring: true,
        check_wiring: true,
    };
    let targets = [TokenTarget::Android, TokenTarget::Ios];
    let run = |android_body: &str, ios_body: &str| {
        fs::write(&android_path, android_body).expect("write android");
        fs::write(&ios_path, ios_body).expect("write ios");
        check_design_tokens(tmp.path(), &bundle, &targets, opts).expect("check")
    };
    let clean = run(&android, &ios);
    assert!(
        clean.is_empty(),
        "complete type wiring must pass: {clean:?}"
    );

    let reordered = android.replacen(
        "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize, lineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight, letterSpacing = (-0.3).sp)",
        "bodyLarge = TextStyle(letterSpacing = (-0.32).sp, fontWeight = FontWeight(500), lineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight, fontSize = GeneratedAgentFlowTypeScale.bodySize)",
        1,
    );
    assert_ne!(reordered, android, "reorder mutation applied");
    let reordered_drift = run(&reordered, &ios);
    assert!(
        reordered_drift.is_empty(),
        "nested arguments before fontSize must pass: {reordered_drift:?}"
    );

    let wrapped = android.replacen(
        "val bodySize = GeneratedAgentFlowTypeScale.bodySize",
        "val bodySize =\n        GeneratedAgentFlowTypeScale.bodySize",
        1,
    );
    assert_ne!(wrapped, android);
    assert!(run(&wrapped, &ios).is_empty());

    let cases = [
        (
            android.replacen(
                "GeneratedAgentFlowTypeScale.bodyLineHeight, letterSpacing = (-0.3).sp)",
                "GeneratedAgentFlowTypeScale.bodyLineHeight, letterSpacing = (-0.3).sp).copy(fontSize = 17.sp)",
                1,
            ),
            ios.clone(),
            "AgentFlowTypography.bodyLarge",
        ),
        (
            android.replacen(
                "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize,",
                "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize * 2,",
                1,
            ),
            ios.clone(),
            "AgentFlowTypography.bodyLarge",
        ),
        (
            android.replacen(
                "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize",
                "bodyLarge = TextStyle(fontSize = 17.sp",
                1,
            ),
            ios.clone(),
            "AgentFlowTypography.bodyLarge",
        ),
        (
            android.replacen(
                "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.bodySize, lineHeight = GeneratedAgentFlowTypeScale.bodyLineHeight",
                "bodyLarge = TextStyle(fontSize = GeneratedAgentFlowTypeScale.titleSize, lineHeight = GeneratedAgentFlowTypeScale.titleLineHeight",
                1,
            ),
            ios.clone(),
            "AgentFlowTypography.bodyLarge",
        ),
        (
            android.replacen(
                "val bodySize = GeneratedAgentFlowTypeScale.bodySize",
                "val bodySize = 17.sp",
                1,
            ),
            ios.clone(),
            "AgentFlowTypeScale.bodySize",
        ),
        (
            android.clone(),
            ios.replacen(
                "public static let body: CGFloat = GeneratedAgentFlowTypeSize.body",
                "public static let body: CGFloat = 17",
                1,
            ),
            "AgentFlowTypeSize.body",
        ),
    ];
    for (android_body, ios_body, needle) in cases {
        assert_ne!(
            (&android_body, &ios_body),
            (&android, &ios),
            "{needle} mutation applied"
        );
        let drift = run(&android_body, &ios_body);
        assert!(
            drift
                .iter()
                .any(|d| d.kind == TokenDriftKind::WiringDrift && d.detail.contains(needle)),
            "expected drift for {needle}: {drift:?}"
        );
    }
}

#[test]
fn fractional_border_token_generates_all_four_platforms_and_rejects_invalid_or_duplicated_wiring() {
    let root = repo_root();
    let tmp = TempDir::new().expect("tempdir");
    let (_, primitives_raw) = seed_sources(&root, tmp.path());

    let bundle = load_bundle(
        &tmp.path().join(COLORS_SOURCE_REL),
        &tmp.path().join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load bundle with fractional focus border");
    let focus = bundle
        .primitives
        .borders
        .iter()
        .find(|b| b.id == "focus")
        .expect("focus border token");
    assert_eq!(focus.px, 1.5);

    let rendered = render_all(&bundle).expect("render all");
    assert!(
        rendered[WEB_TOKENS_OUT_REL].contains("  --border-focus: 1.5px;\n"),
        "web css missing --border-focus: 1.5px"
    );
    assert!(
        rendered[GPUI_TOKENS_OUT_REL].contains("    pub const FOCUS: f32 = 1.5;\n"),
        "gpui rs missing pub const FOCUS: f32 = 1.5"
    );
    assert!(
        rendered[ANDROID_TOKENS_OUT_REL].contains("    val focus = 1.5.dp\n"),
        "android kt missing val focus = 1.5.dp"
    );
    assert!(
        rendered[IOS_TOKENS_OUT_REL].contains("    static let focus: CGFloat = 1.5\n"),
        "ios swift missing static let focus: CGFloat = 1.5"
    );

    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("write initial");
    let before_web = fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web");
    let before_gpui = fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui");
    let before_android =
        fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android");
    let before_ios = fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios");

    let updated_primitives = primitives_raw.replacen("\"px\": 1.5,", "\"px\": 1.75,", 1);
    assert_ne!(updated_primitives, primitives_raw);
    let updated_path = tmp.path().join("updated-primitives.json");
    fs::write(&updated_path, &updated_primitives).expect("write updated primitives");
    let updated_bundle = load_bundle(&tmp.path().join(COLORS_SOURCE_REL), &updated_path)
        .expect("load updated fractional border");
    write_design_tokens(tmp.path(), &updated_bundle, &TokenTarget::ALL).expect("write updated");

    assert_only_matching_lines_changed(
        &before_web,
        &fs::read_to_string(tmp.path().join(WEB_TOKENS_OUT_REL)).expect("web after"),
        "--border-focus: 1.75px;",
        "web fractional border",
    );
    assert_only_matching_lines_changed(
        &before_gpui,
        &fs::read_to_string(tmp.path().join(GPUI_TOKENS_OUT_REL)).expect("gpui after"),
        "pub const FOCUS: f32 = 1.75;",
        "gpui fractional border",
    );
    assert_only_matching_lines_changed(
        &before_android,
        &fs::read_to_string(tmp.path().join(ANDROID_TOKENS_OUT_REL)).expect("android after"),
        "val focus = 1.75.dp",
        "android fractional border",
    );
    assert_only_matching_lines_changed(
        &before_ios,
        &fs::read_to_string(tmp.path().join(IOS_TOKENS_OUT_REL)).expect("ios after"),
        "static let focus: CGFloat = 1.75",
        "ios fractional border",
    );

    write_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL).expect("restore initial");

    let colors_path = tmp.path().join(COLORS_SOURCE_REL);
    let bad_primitives_path = tmp.path().join("bad-border-primitives.json");
    let reject_border = |mutate: &dyn Fn(&mut serde_json::Value), needle: &str| {
        let mut json: serde_json::Value =
            serde_json::from_str(&primitives_raw).expect("parse primitives json");
        mutate(&mut json);
        fs::write(
            &bad_primitives_path,
            serde_json::to_string_pretty(&json).expect("serialize bad primitives"),
        )
        .expect("write bad primitives");
        let err = load_bundle(&colors_path, &bad_primitives_path).expect_err(needle);
        assert!(err.contains(needle), "expected {needle:?} in {err:?}");
    };
    reject_border(
        &|json| {
            json["borders"][1]["px"] = serde_json::json!(0.0);
        },
        "strictly ascending > 0",
    );
    reject_border(
        &|json| {
            json["borders"][1]["px"] = serde_json::json!(-0.5);
        },
        "strictly ascending > 0",
    );
    reject_border(
        &|json| {
            json["borders"][1]["px"] = serde_json::json!(1.0);
        },
        "strictly ascending > 0",
    );
    reject_border(
        &|json| {
            json["borders"][1]["px"] = serde_json::json!(2.5);
        },
        "strictly ascending > 0",
    );
    reject_border(
        &|json| {
            let borders = json["borders"].as_array_mut().expect("borders array");
            borders.retain(|b| b.get("id").and_then(serde_json::Value::as_str) != Some("focus"));
        },
        "missing required border token \"focus\"",
    );

    let mut non_finite_bundle = bundle.clone();
    non_finite_bundle.primitives.borders[1].px = f64::NAN;
    let nan_err = af_desk_tools::design_tokens::validate_bundle(&non_finite_bundle)
        .expect_err("NaN border px must fail");
    assert!(nan_err.contains("finite"));

    let valid_web = "@import \"./styles/generated-tokens.css\";\n.app { color: var(--fg); }\n";
    let valid_gpui = build_valid_gpui_wiring(&bundle).replacen(
        "pub mod border {\n    pub use super::generated_tokens::border::*;\n}",
        "pub mod border {\n    pub use super::generated_tokens::border::*;\n    pub mod legacy {\n        pub const W1_5: f32 = super::FOCUS;\n    }\n}",
        1,
    );
    let valid_android = build_valid_android_wiring(&bundle);
    let valid_ios = build_valid_ios_wiring(&bundle);

    for (rel, body) in [
        (WEB_WIRING_REL, valid_web),
        (GPUI_WIRING_REL, valid_gpui.as_str()),
        (ANDROID_WIRING_REL, valid_android.as_str()),
        (IOS_WIRING_REL, valid_ios.as_str()),
    ] {
        let p = tmp.path().join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, body).expect("write wiring");
    }

    let strict_opts = CheckOptions {
        strict_wiring: true,
        check_wiring: true,
    };
    let clean = check_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL, strict_opts)
        .expect("check clean focus border wiring");
    assert!(
        clean.is_empty(),
        "delegated focus border (including GPUI border::legacy::W1_5 = super::FOCUS) must pass: {clean:?}"
    );

    fs::write(
        tmp.path().join(WEB_WIRING_REL),
        format!("{valid_web}:root {{ --border-focus: 1.5px; }}\n"),
    )
    .expect("override web focus border");
    fs::write(
        tmp.path().join(GPUI_WIRING_REL),
        valid_gpui.replacen(
            "pub const W1_5: f32 = super::FOCUS;",
            "pub const W1_5: f32 = 1.5;",
            1,
        ),
    )
    .expect("override gpui legacy border");
    fs::write(
        tmp.path().join(ANDROID_WIRING_REL),
        valid_android.replacen(
            "val focus = GeneratedAgentFlowBorder.focus",
            "val focus = 1.5.dp",
            1,
        ),
    )
    .expect("override android focus border");
    fs::write(
        tmp.path().join(IOS_WIRING_REL),
        valid_ios.replacen(
            "public static let focus: CGFloat = GeneratedAgentFlowBorder.focus",
            "public static let focus: CGFloat = 1.5",
            1,
        ),
    )
    .expect("override ios focus border");

    let border_drift = check_design_tokens(tmp.path(), &bundle, &TokenTarget::ALL, strict_opts)
        .expect("check focus border overrides");
    for (rel, needle) in [
        (WEB_WIRING_REL, "--border-focus"),
        (GPUI_WIRING_REL, "W1_5 = 1.5"),
        (ANDROID_WIRING_REL, "AgentFlowBorder.focus"),
        (IOS_WIRING_REL, "AgentFlowBorder.focus"),
    ] {
        assert!(
            border_drift.iter().any(|d| d.path == rel
                && d.kind == TokenDriftKind::WiringDrift
                && d.detail.contains(needle)),
            "expected WiringDrift containing {needle:?} for {rel}, got: {border_drift:?}"
        );
    }

    fs::write(
        tmp.path().join(GPUI_WIRING_REL),
        valid_gpui.replacen(
            "pub use super::generated_tokens::border::*;",
            "pub use super::generated_tokens::border::*;\n    pub const FOCUS: f32 = 1.5;",
            1,
        ),
    )
    .expect("override gpui FOCUS const");
    let gpui_const_drift =
        check_design_tokens(tmp.path(), &bundle, &[TokenTarget::Gpui], strict_opts)
            .expect("check gpui FOCUS manual const");
    assert!(
        gpui_const_drift.iter().any(|d| {
            d.path == GPUI_WIRING_REL
                && d.kind == TokenDriftKind::WiringDrift
                && d.detail.contains("border::FOCUS")
        }),
        "manual border::FOCUS in GPUI theme.rs must be rejected: {gpui_const_drift:?}"
    );
}

#[test]
fn web_gpui_targets_do_not_change_mobile_outputs() {
    let root = repo_root();
    let mut bundle = load_bundle(
        &root.join(COLORS_SOURCE_REL),
        &root.join(PRIMITIVES_SOURCE_REL),
    )
    .expect("load tokens");
    let before = render_all(&bundle).expect("all targets");
    bundle.primitives.typography.retain(|t| t.id != "message");
    bundle
        .primitives
        .durations
        .retain(|t| !matches!(t.id.as_str(), "dur_enter" | "dur_exit"));
    bundle
        .primitives
        .component_sizes
        .retain(|t| t.id != "r_button");
    let without = render_all(&bundle).expect("shared targets");
    for target in [TokenTarget::Android, TokenTarget::Ios] {
        assert_eq!(before[target.rel_path()], without[target.rel_path()]);
    }
    for (target, symbols) in [
        (
            TokenTarget::Web,
            ["--t-message", "--dur-exit", "--dur-enter", "--r-button"],
        ),
        (
            TokenTarget::Gpui,
            ["MESSAGE", "DUR_EXIT", "DUR_ENTER", "BUTTON_RADIUS"],
        ),
    ] {
        for symbol in symbols {
            assert!(before[target.rel_path()].contains(symbol), "{symbol}");
            assert!(!without[target.rel_path()].contains(symbol), "{symbol}");
        }
    }
}

#[test]
fn required_tokens_cannot_be_restricted_and_unknown_targets_are_rejected() {
    let tmp = TempDir::new().expect("temp");
    let (_, primitives) = seed_sources(&repo_root(), tmp.path());
    let path = tmp.path().join(PRIMITIVES_SOURCE_REL);
    for (id, targets) in [
        ("body", "web_gpui"),
        ("control_md", "web_gpui"),
        ("dur_1", "web_gpui"),
        ("body", "unknown"),
    ] {
        let raw = primitives.replace(
            &format!("\"id\": \"{id}\","),
            &format!("\"id\": \"{id}\", \"targets\": \"{targets}\","),
        );
        assert_ne!(primitives, raw);
        fs::write(&path, raw).expect("update source");
        let err =
            load_bundle(&tmp.path().join(COLORS_SOURCE_REL), &path).expect_err("invalid target");
        assert!(
            err.contains(if targets == "unknown" {
                "unknown variant"
            } else {
                "must target all platforms"
            }),
            "{err}"
        );
    }
}

#[test]
fn rgba_and_var_web_color_values_validate_and_reject_invalid_or_cyclic_refs() {
    let tmp = TempDir::new().expect("temp");
    let root = repo_root();
    let (colors_raw, _) = seed_sources(&root, tmp.path());
    let colors_path = tmp.path().join(COLORS_SOURCE_REL);
    let primitives_path = tmp.path().join(PRIMITIVES_SOURCE_REL);

    let bundle = load_bundle(&colors_path, &primitives_path).expect("load live bundle");
    let web_css = render_all(&bundle).expect("render")[WEB_TOKENS_OUT_REL].clone();
    let (_, dark_block) = web_css
        .split_once(".dark,\n[data-theme=\"dark\"] {\n")
        .expect("dark block");
    assert!(web_css.contains("  --hov: rgba(0, 0, 0, 0.045);\n"));
    assert!(web_css.contains("  --hov: rgba(255, 255, 255, 0.06);\n"));
    assert!(web_css.contains("  --sel: rgba(0, 0, 0, 0.08);\n"));
    assert!(web_css.contains("  --sel: rgba(255, 255, 255, 0.1);\n"));
    assert!(web_css.contains("  --tint: var(--sel);\n"));
    assert!(dark_block.contains("  --tint: var(--sel);\n"));
    assert!(web_css.contains("  --edge: rgba(0, 0, 0, 0.18);\n"));
    assert!(web_css.contains("  --edge: rgba(255, 255, 255, 0.2);\n"));
    assert!(web_css.contains("  --scrim: rgba(0, 0, 0, 0.32);\n"));
    assert!(web_css.contains("  --scrim: rgba(0, 0, 0, 0.6);\n"));
    assert!(web_css.contains("  --ring: var(--fg3);\n"));
    assert!(dark_block.contains("  --ring: var(--fg3);\n"));

    let bad_path = tmp.path().join("bad-colors-rgba-var.json");
    let reject = |mutate: &dyn Fn(&mut serde_json::Value), needle: &str| {
        let mut json: serde_json::Value =
            serde_json::from_str(&colors_raw).expect("parse colors json");
        mutate(&mut json);
        fs::write(
            &bad_path,
            serde_json::to_string_pretty(&json).expect("serialize"),
        )
        .expect("write bad colors");
        let err = load_bundle(&bad_path, &primitives_path).expect_err(needle);
        assert!(err.contains(needle), "expected {needle:?} in {err:?}");
    };
    let set_web = |json: &mut serde_json::Value, id: &str, theme: &str, value: &str| {
        let entry = json["tokens"]
            .as_array_mut()
            .expect("tokens array")
            .iter_mut()
            .find(|t| t["id"].as_str() == Some(id))
            .expect("token entry");
        entry[theme]["web"] = serde_json::Value::String(value.to_string());
    };

    reject(
        &|json| set_web(json, "hov", "light", "rgba(0, 0, 0)"),
        "4 components",
    );
    reject(
        &|json| set_web(json, "hov", "light", "rgba(256, 0, 0, 0.1)"),
        "0..=255",
    );
    reject(
        &|json| set_web(json, "hov", "light", "rgba(0, 0, 0, 1.5)"),
        "0..=1",
    );
    reject(
        &|json| set_web(json, "hov", "light", "rgba(0, 0, 0, .5e0)"),
        "is invalid",
    );
    reject(
        &|json| set_web(json, "hov", "light", "rgba(0, 0, 0, 0.)"),
        "is invalid",
    );
    reject(
        &|json| set_web(json, "hov", "light", "rgba(0, 0, 0, 1.)"),
        "is invalid",
    );
    reject(
        &|json| set_web(json, "tint", "light", "var(--does-not-exist)"),
        "undefined color css var",
    );
    reject(
        &|json| set_web(json, "tint", "light", "var(--r-xs)"),
        "undefined color css var",
    );
    reject(
        &|json| set_web(json, "tint", "light", "var(--op-scrim)"),
        "undefined color css var",
    );
    reject(
        &|json| set_web(json, "tint", "light", "var(--term-blue)"),
        "undefined color css var",
    );
    reject(
        &|json| set_web(json, "tint", "light", "var(--sel, #000)"),
        "invalid var",
    );
    reject(
        &|json| {
            set_web(json, "tint", "light", "var(--sel)");
            set_web(json, "sel", "light", "var(--tint)");
        },
        "cyclic",
    );
    reject(
        &|json| {
            json["terminal"][4]["dark"]["web"] = serde_json::json!("var(--r-xs)");
        },
        "undefined color css var",
    );
    reject(
        &|json| {
            json["terminal"][4]["dark"]["web"] = serde_json::json!("var(--term-cyan)");
            json["terminal"][6]["dark"]["web"] = serde_json::json!("var(--term-blue)");
        },
        "cyclic",
    );
}
