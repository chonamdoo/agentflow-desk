use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::eval_golden::load_json_object;
use serde_json::json;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(prefix: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .join("tools/eval-golden")
}

#[test]
fn cli_fixture_and_compare_modes() {
    let bin = env!("CARGO_BIN_EXE_af-eval-golden");
    let gdir = golden_dir();
    let tmp = temp_dir("af-eval-golden-cli");
    let base_out = tmp.join("baseline.json");
    let cand_out = tmp.join("candidate.json");
    let cmp_out = tmp.join("compare.json");

    let base_proc = Command::new(bin)
        .args([
            "--mode",
            "fixture",
            "--trials",
            "3",
            "--profile",
            "baseline",
            "--tasks",
            &gdir.join("tasks.json").display().to_string(),
            "--fixtures-dir",
            &gdir.join("fixtures").display().to_string(),
            "--output",
            &base_out.display().to_string(),
        ])
        .output()
        .expect("run baseline");
    assert!(
        base_proc.status.success(),
        "baseline failed: {}",
        String::from_utf8_lossy(&base_proc.stderr)
    );

    let cand_proc = Command::new(bin)
        .args([
            "--mode",
            "fixture",
            "--trials",
            "3",
            "--profile",
            "candidate",
            "--tasks",
            &gdir.join("tasks.json").display().to_string(),
            "--fixtures-dir",
            &gdir.join("fixtures").display().to_string(),
            "--output",
            &cand_out.display().to_string(),
        ])
        .output()
        .expect("run candidate");
    assert!(
        cand_proc.status.success(),
        "candidate failed: {}",
        String::from_utf8_lossy(&cand_proc.stderr)
    );

    let cmp_proc = Command::new(bin)
        .args([
            "--compare",
            &base_out.display().to_string(),
            &cand_out.display().to_string(),
            "--output",
            &cmp_out.display().to_string(),
        ])
        .output()
        .expect("run compare");
    assert!(
        cmp_proc.status.success(),
        "compare failed: {}",
        String::from_utf8_lossy(&cmp_proc.stderr)
    );
    let stdout = String::from_utf8_lossy(&cmp_proc.stdout);
    assert!(stdout.contains("KEEP_SUBAGENT"));
    assert!(stdout.contains("FOLD"));

    let saved = load_json_object(&cmp_out).expect("load compare json");
    assert_eq!(saved["summary"]["fold_count"], json!(8));
    assert_eq!(saved["summary"]["keep_subagent_count"], json!(2));

    let bad_trials = Command::new(bin)
        .args(["--trials", "0"])
        .output()
        .expect("run bad trials");
    assert_eq!(bad_trials.status.code(), Some(2));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn cli_d22_pairs_stratified_report() {
    let bin = env!("CARGO_BIN_EXE_af-eval-golden");
    let gdir = golden_dir();
    let tmp = temp_dir("af-eval-golden-d22");
    let d22_out = tmp.join("d22.json");

    let proc_out = Command::new(bin)
        .args([
            "--d22-pairs",
            &gdir
                .join("fixtures/d22_synthetic_pairs.json")
                .display()
                .to_string(),
            "--output",
            &d22_out.display().to_string(),
        ])
        .output()
        .expect("run d22-pairs");
    assert!(
        proc_out.status.success(),
        "d22-pairs failed: {}",
        String::from_utf8_lossy(&proc_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&proc_out.stdout);
    assert!(stdout.contains("hold_synthetic_only"));
    assert!(stdout.contains("independent_research"));
    assert!(stdout.contains("managed_coding"));

    let saved = load_json_object(&d22_out).expect("load d22 json");
    assert_eq!(
        saved["summary"]["overall_verdict"],
        json!("hold_synthetic_only")
    );
    assert_eq!(saved["summary"]["live_activation_unlocked"], json!(false));
    assert_eq!(saved["summary"]["total_missing_cost_pairs"], json!(1));
    assert_eq!(saved["summary"]["total_synthetic_pairs"], json!(12));

    let conflict = Command::new(bin)
        .args([
            "--d22-pairs",
            &gdir
                .join("fixtures/d22_synthetic_pairs.json")
                .display()
                .to_string(),
            "--compare",
            &d22_out.display().to_string(),
            &d22_out.display().to_string(),
        ])
        .output()
        .expect("run conflicting flags");
    assert_eq!(conflict.status.code(), Some(2));

    let _ = fs::remove_dir_all(&tmp);
}
