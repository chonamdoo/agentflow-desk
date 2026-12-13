#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use af_desk_tools::spacing_tokens::{
    ANDROID_SPACING_OUT_REL, GPUI_SPACING_OUT_REL, IOS_SPACING_OUT_REL, SPACING_SOURCE_REL,
    SpacingDriftEntry, SpacingDriftKind, WEB_SPACING_OUT_REL, check_spacing_tokens, load_spec,
    render_all, write_spacing_tokens,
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
    let source_raw = fs::read_to_string(repo_root().join(SPACING_SOURCE_REL)).expect("read source");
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
    assert!(check_initial.status.success());

    let mutated = source_raw.replace(
        "\"id\": \"s3u\",\n      \"px\": 12,",
        "\"id\": \"s3u\",\n      \"px\": 13,",
    );
    assert_ne!(mutated, source_raw, "mutation must modify s3u px");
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

    assert!(web.contains("--s3u: 13px;"), "web missing 13px:\n{web}");
    assert!(
        gpui.contains("pub const S3U: f32 = 13.0;"),
        "gpui missing 13.0:\n{gpui}"
    );
    assert!(
        android.contains("val s3u = 13.dp"),
        "android missing 13.dp:\n{android}"
    );
    assert!(
        ios.contains("static let u3: CGFloat = 13"),
        "ios missing 13:\n{ios}"
    );

    let check_after = Command::new(bin_path())
        .args(["gen-spacing-tokens", "--check", "--repo-root"])
        .arg(tmp.path())
        .output()
        .expect("post-write check");
    assert!(check_after.status.success());
}

#[test]
fn missing_generated_file_fails_check_and_repeated_writes_are_deterministic() {
    let tmp = TempDir::new().expect("tempdir");
    let spec = load_spec(&repo_root().join(SPACING_SOURCE_REL)).expect("load spec");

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
    assert_eq!(
        drift,
        vec![SpacingDriftEntry {
            path: IOS_SPACING_OUT_REL.to_string(),
            kind: SpacingDriftKind::Missing,
        }]
    );
}

#[test]
fn invalid_spec_and_cli_flags_fail_closed() {
    let tmp = TempDir::new().expect("tempdir");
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

    let err = load_spec(&bad_source).expect_err("non-ascending px must fail");
    assert!(err.contains("strictly greater"));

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
