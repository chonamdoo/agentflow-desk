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
    assert_eq!(bundle.colors.tokens.len(), 39);
    assert_eq!(bundle.primitives.radii.len(), 7);
    assert_eq!(bundle.primitives.typography.len(), 8);
    assert_eq!(bundle.primitives.borders.len(), 2);
    assert_eq!(bundle.primitives.durations.len(), 4);
    assert_eq!(bundle.primitives.opacity.len(), 5);
    assert_eq!(bundle.primitives.component_sizes.len(), 8);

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
        stdout.contains("gen-design-tokens: OK") && stdout.contains("39 colors"),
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

    let mutated_colors = colors_raw.replace(
        "\"dark\": { \"web\": \"oklch(0.73 0.145 240)\", \"gpui\": \"#70cfe8\", \"android\": \"#70CFE8\", \"ios\": \"#70CFE8\" }",
        "\"dark\": { \"web\": \"oklch(0.74 0.155 242)\", \"gpui\": \"#72d2eb\", \"android\": \"#72D2EB\", \"ios\": \"#72D2EB\" }",
    );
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
        "\"id\": \"control_md\",\n      \"symbols\": { \"css\": \"--sz-control-md\", \"rust\": \"CONTROL_MD\", \"kotlin\": \"controlMd\", \"swift\": \"controlMd\" },\n      \"values\": { \"web\": 34, \"gpui\": 34, \"android\": 48, \"ios\": 48 }",
        "\"id\": \"control_md\",\n      \"symbols\": { \"css\": \"--sz-control-md\", \"rust\": \"CONTROL_MD\", \"kotlin\": \"controlMd\", \"swift\": \"controlMd\" },\n      \"values\": { \"web\": 36, \"gpui\": 36, \"android\": 50, \"ios\": 50 }",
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
        "--sz-control-md: 36px;",
        "web size",
    );
    assert_only_matching_lines_changed(
        &before_gpui,
        &after_gpui,
        "pub const CONTROL_MD: f32 = 36.0;",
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
        "static let controlMd: CGFloat = 50",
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

    fs::write(
        &bad_colors_path,
        colors_raw.replace("\"#fcfbfd\"", "\"not-a-hex\""),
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
