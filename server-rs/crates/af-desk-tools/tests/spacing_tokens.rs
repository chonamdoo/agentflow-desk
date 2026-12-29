#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use af_desk_tools::spacing_tokens::{
    ANDROID_SPACING_OUT_REL, ANDROID_WIRING_REL, GPUI_SPACING_OUT_REL, GPUI_WIRING_REL,
    IOS_SPACING_OUT_REL, IOS_WIRING_REL, SPACING_SOURCE_REL, SpacingDriftKind, WEB_SPACING_OUT_REL,
    WEB_WIRING_REL, check_spacing_tokens, load_spec, render_all, write_spacing_tokens,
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

fn copy_wiring_files(src_root: &Path, dst_root: &Path) {
    for rel in [
        WEB_WIRING_REL,
        GPUI_WIRING_REL,
        ANDROID_WIRING_REL,
        IOS_WIRING_REL,
    ] {
        let src = src_root.join(rel);
        let dst = dst_root.join(rel);
        fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
        fs::copy(&src, &dst).expect("copy wiring file");
    }
}

#[test]
fn live_repo_spacing_tokens_match_source_of_truth() {
    let root = repo_root();
    let spec = load_spec(&root.join(SPACING_SOURCE_REL)).expect("load live spacing.json");
    assert_eq!(spec.tokens.len(), 13);
    let drift = check_spacing_tokens(&root, &spec).expect("check live spacing tokens");
    assert!(drift.is_empty(), "live spacing drift detected: {drift:?}");

    let output = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--check", "--repo-root"])
        .arg(&root)
        .output()
        .expect("run gen-spacing-tokens --check");
    assert!(
        output.status.success(),
        "expected rc=0, got {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("gen-spacing-tokens: OK (4 files, 13 tokens)"));
}

#[test]
fn changing_single_source_value_propagates_to_all_four_platforms_and_fails_check_until_regenerated()
{
    let tmp = TempDir::new().expect("tempdir");
    let root = repo_root();
    copy_wiring_files(&root, tmp.path());

    let source_raw = fs::read_to_string(root.join(SPACING_SOURCE_REL)).expect("read source");
    let tmp_source = tmp.path().join(SPACING_SOURCE_REL);
    fs::create_dir_all(tmp_source.parent().expect("parent")).expect("mkdir");
    fs::write(&tmp_source, &source_raw).expect("write original source");

    let write_initial = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--write", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("initial write");
    assert!(write_initial.status.success());

    let check_initial = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--check", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("initial check");
    assert!(
        check_initial.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_initial.stderr)
    );

    let mutated = source_raw.replace(
        "\"id\": \"s8u\",\n      \"px\": 48,",
        "\"id\": \"s8u\",\n      \"px\": 52,",
    );
    assert_ne!(mutated, source_raw, "mutation must modify s8u px");
    fs::write(&tmp_source, &mutated).expect("write mutated source");

    let check_drifted = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--check", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("drifted check");
    assert!(
        !check_drifted.status.success(),
        "expected --check to fail after mutating spacing.json"
    );
    assert_eq!(check_drifted.status.code(), Some(1));
    let drift_stderr = String::from_utf8_lossy(&check_drifted.stderr);
    for rel in [
        WEB_SPACING_OUT_REL,
        GPUI_SPACING_OUT_REL,
        ANDROID_SPACING_OUT_REL,
        IOS_SPACING_OUT_REL,
    ] {
        assert!(
            drift_stderr.contains(rel),
            "expected drift stderr to name {rel}, got:\n{drift_stderr}"
        );
    }

    let write_updated = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--write", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("updated write");
    assert!(write_updated.status.success());

    let web = fs::read_to_string(tmp.path().join(WEB_SPACING_OUT_REL)).expect("read web");
    let gpui = fs::read_to_string(tmp.path().join(GPUI_SPACING_OUT_REL)).expect("read gpui");
    let android =
        fs::read_to_string(tmp.path().join(ANDROID_SPACING_OUT_REL)).expect("read android");
    let ios = fs::read_to_string(tmp.path().join(IOS_SPACING_OUT_REL)).expect("read ios");

    assert!(web.contains("--s8u: 52px;"), "web missing 52px:\n{web}");
    assert!(
        gpui.contains("pub const S8U: f32 = 52.0;"),
        "gpui missing 52.0:\n{gpui}"
    );
    assert!(
        android.contains("val s8u = 52.dp"),
        "android missing 52.dp:\n{android}"
    );
    assert_eq!(
        android.matches("val zero = 0.dp").count(),
        1,
        "android must emit zero once:\n{android}"
    );
    assert!(
        ios.contains("static let u8: CGFloat = 52"),
        "ios missing 52:\n{ios}"
    );

    let check_after = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--check", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("post-write check");
    assert!(check_after.status.success());
}

#[test]
fn manual_override_in_any_platform_wiring_file_fails_check() {
    let root = repo_root();
    let source_raw = fs::read_to_string(root.join(SPACING_SOURCE_REL)).expect("read source");

    let mutations = [
        (
            WEB_WIRING_REL,
            "@import \"./styles/generated-spacing.css\";",
            "",
        ),
        (
            WEB_WIRING_REL,
            ":root,\n[data-theme=\"light\"] {",
            ":root,\n[data-theme=\"light\"] {\n  --s3u: 14px;",
        ),
        (
            WEB_WIRING_REL,
            ":root,\n[data-theme=\"light\"] {",
            ":root,\n[data-theme=\"light\"] {\n}\n:root { --s3u: 99px; }\n:root,\n[data-theme=\"light\"] {",
        ),
        (
            WEB_WIRING_REL,
            ":root,\n[data-theme=\"light\"] {",
            ":root,\n[data-theme=\"light\"] {\n  --s3u : 99px;",
        ),
        (
            GPUI_WIRING_REL,
            "pub const SPACE_SCALE: [f32; generated_spacing::SPACE_SCALE.len()] = generated_spacing::SPACE_SCALE;",
            "pub const SPACE_SCALE: [f32; 13] = [0.0; 13];",
        ),
        (
            ANDROID_WIRING_REL,
            "val zero = GeneratedAgentFlowSpacing.zero",
            "",
        ),
        (
            ANDROID_WIRING_REL,
            "val zero = GeneratedAgentFlowSpacing.zero",
            "val zero = 0.dp",
        ),
        (
            ANDROID_WIRING_REL,
            "val s3u = GeneratedAgentFlowSpacing.s3u",
            "val s3u = 14.dp",
        ),
        (
            IOS_WIRING_REL,
            "public static let u3: CGFloat = GeneratedAgentFlowSpace.u3",
            "public static let u3: CGFloat = 14",
        ),
    ];

    for (rel, needle, replacement) in mutations {
        let tmp = TempDir::new().expect("tempdir");
        copy_wiring_files(&root, tmp.path());
        let tmp_source = tmp.path().join(SPACING_SOURCE_REL);
        fs::create_dir_all(tmp_source.parent().expect("parent")).expect("mkdir");
        fs::write(&tmp_source, &source_raw).expect("write source");
        let spec = load_spec(&tmp_source).expect("load spec");
        write_spacing_tokens(tmp.path(), &spec).expect("write generated");

        let wiring_path = tmp.path().join(rel);
        let original = fs::read_to_string(&wiring_path).expect("read wiring");
        let mutated = original.replacen(needle, replacement, 1);
        assert_ne!(mutated, original, "mutation must change {rel}");
        fs::write(&wiring_path, mutated).expect("write mutated wiring");

        let check = Command::new(bin_path())
            .args(["gen-spacing-tokens", "--check", "--repo-root"])
            .arg(tmp.path())
            .output()
            .expect("check wiring drift");
        assert_eq!(
            check.status.code(),
            Some(1),
            "expected wiring override in {rel} to fail --check"
        );
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            stderr.contains(rel) && stderr.contains("WiringDrift"),
            "expected WiringDrift for {rel}, got:\n{stderr}"
        );
    }
}

#[test]
fn missing_generated_file_fails_check_and_repeated_writes_are_deterministic() {
    let tmp = TempDir::new().expect("tempdir");
    let root = repo_root();
    copy_wiring_files(&root, tmp.path());
    let spec = load_spec(&root.join(SPACING_SOURCE_REL)).expect("load spec");

    let count = write_spacing_tokens(tmp.path(), &spec).expect("first write");
    assert_eq!(count, 4);
    let snapshot_first = render_all(&spec);

    write_spacing_tokens(tmp.path(), &spec).expect("second write");
    for (rel, expected) in &snapshot_first {
        let actual = fs::read_to_string(tmp.path().join(rel)).expect("read written");
        assert_eq!(&actual, expected);
    }

    fs::remove_file(tmp.path().join(IOS_SPACING_OUT_REL)).expect("remove ios output");
    let drift = check_spacing_tokens(tmp.path(), &spec).expect("check after delete");
    assert_eq!(drift.len(), 1);
    assert_eq!(drift[0].path, IOS_SPACING_OUT_REL);
    assert_eq!(drift[0].kind, SpacingDriftKind::Missing);
}

#[test]
fn invalid_spec_missing_required_symbol_half_step_mismatch_and_cli_flags_fail_closed() {
    let tmp = TempDir::new().expect("tempdir");
    let root = repo_root();
    let valid_raw = fs::read_to_string(root.join(SPACING_SOURCE_REL)).expect("read source");

    let bad_source = tmp.path().join(SPACING_SOURCE_REL);
    fs::create_dir_all(bad_source.parent().expect("parent")).expect("mkdir");
    fs::write(
        &bad_source,
        r#"{
  "schema": "agentflow.design.spacing.v1",
  "base_unit_px": 4,
  "tokens": [
    { "id": "s2u", "px": 8, "css": "--s2u", "rust": "S2U", "kotlin": "s2u", "swift": "u2", "half_step": false },
    { "id": "s1u", "px": 4, "css": "--s1u", "rust": "S1U", "kotlin": "s1u", "swift": "u1", "half_step": false }
  ]
}"#,
    )
    .expect("write non-ascending spec");
    assert!(
        load_spec(&bad_source)
            .expect_err("non-ascending px must fail")
            .contains("strictly greater")
    );

    let missing_half = valid_raw.replace(
        "    {\n      \"id\": \"s0_5u\",\n      \"px\": 2,\n      \"css\": \"--s0_5u\",\n      \"rust\": \"S0_5U\",\n      \"kotlin\": \"s0_5u\",\n      \"swift\": \"u0_5\",\n      \"half_step\": true\n    },\n",
        "",
    );
    fs::write(&bad_source, &missing_half).expect("write missing required token");
    assert!(
        load_spec(&bad_source)
            .expect_err("missing required token must fail")
            .contains("missing required spacing token")
    );

    let bad_half_px = valid_raw.replace(
        "\"id\": \"s3u\",\n      \"px\": 12,",
        "\"id\": \"s3u\",\n      \"px\": 13,",
    );
    fs::write(&bad_source, &bad_half_px).expect("write misaligned full-step px");
    assert!(
        load_spec(&bad_source)
            .expect_err("misaligned full-step px must fail")
            .contains("multiple of base_unit_px")
    );

    let reserved_zero = valid_raw.replace("\"kotlin\": \"s3u\",", "\"kotlin\": \"zero\",");
    assert_ne!(reserved_zero, valid_raw);
    fs::write(&bad_source, &reserved_zero).expect("write reserved kotlin zero ident");
    assert!(
        load_spec(&bad_source)
            .expect_err("kotlin ident zero must fail")
            .contains("reserved for the shared zero spacing token")
    );

    let bad_base = valid_raw.replace("\"base_unit_px\": 4,", "\"base_unit_px\": 3,");
    fs::write(&bad_source, &bad_base).expect("write odd base_unit_px");
    assert!(
        load_spec(&bad_source)
            .expect_err("odd base_unit_px must fail")
            .contains("positive even integer")
    );

    let missing_mode = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("missing mode");
    assert_eq!(missing_mode.status.code(), Some(2));

    let both_modes = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--write", "--check", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("both modes");
    assert_eq!(both_modes.status.code(), Some(2));
}
