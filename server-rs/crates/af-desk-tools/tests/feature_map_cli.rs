use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

#[test]
fn feature_map_cli_passes_main_bundle_json_and_self_test() {
    let bin = env!("CARGO_BIN_EXE_af-feature-map-check");
    let root = repo_root();

    let main_run = Command::new(bin)
        .args(["--repo-root", &root.display().to_string()])
        .output()
        .expect("run main");
    assert!(
        main_run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&main_run.stderr)
    );
    assert!(
        String::from_utf8_lossy(&main_run.stdout)
            .contains("PASS: Desk Feature Map selectors verified")
    );

    let skill_run = Command::new(bin)
        .args([
            "--repo-root",
            &root.display().to_string(),
            "--feature-map",
            "skills/desk/control-desk/1.0.0/references/desk-feature-map.md",
            "--format",
            "json",
        ])
        .output()
        .expect("run skill map");
    assert!(skill_run.status.success());
    let parsed: Value = serde_json::from_slice(&skill_run.stdout).expect("valid json");
    assert_eq!(parsed["ok"], Value::Bool(true));

    let self_test = Command::new(bin)
        .args(["--repo-root", &root.display().to_string(), "--self-test"])
        .output()
        .expect("run self-test");
    assert!(self_test.status.success());
    assert!(
        String::from_utf8_lossy(&self_test.stdout).contains("7/7 disable-to-fail drift probes")
    );

    let missing_map = Command::new(bin)
        .args([
            "--repo-root",
            &root.display().to_string(),
            "--feature-map",
            "does-not-exist.md",
        ])
        .output()
        .expect("run missing map");
    assert_eq!(missing_map.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing_map.stderr).contains("Feature map not found"));

    let bad_arg = Command::new(bin)
        .args(["--unknown-flag"])
        .output()
        .expect("run bad flag");
    assert_eq!(bad_arg.status.code(), Some(2));
}
