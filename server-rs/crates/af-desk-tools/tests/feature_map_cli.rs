use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::feature_map_web_controls::{WEB_CONTROLS_BASELINE, write_web_control_fixture};
use serde_json::Value;

static FIXTURE_SEQ: AtomicU64 = AtomicU64::new(0);

const NEW_ACTION_SOURCE: &str =
    "export const N = () => <Button data-testid=\"probe-new-action\" />;\n";
const NEW_ACTION_MAP: &str = "`testid:probe-new-action`\n";
const CLEAN_BASELINE: &str = "probe-legacy-action\n";

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(extra_source: &str, extra_map: &str, baseline: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-fm-webctl-cli-{}-{nanos:x}-{}",
            std::process::id(),
            FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("mkdir fixture");
        write_web_control_fixture(&root, extra_source, extra_map, baseline).expect("fixture");
        Self { root }
    }

    fn rewrite(&self, extra_source: &str, extra_map: &str, baseline: &str) {
        write_web_control_fixture(&self.root, extra_source, extra_map, baseline).expect("fixture");
    }

    fn run(&self, extra: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_af-feature-map-check"))
            .args(["--repo-root", &self.root.display().to_string()])
            .args(extra)
            .output()
            .expect("run fixture")
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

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
    let main_stdout = String::from_utf8_lossy(&main_run.stdout);
    assert!(main_stdout.contains("PASS: Desk Feature Map selectors verified"));
    assert!(
        main_stdout.contains("PASS [web-controls]: "),
        "{main_stdout}"
    );

    let skill_run = Command::new(bin)
        .args([
            "--repo-root",
            &root.display().to_string(),
            "--feature-map",
            "skills/desk/control-desk/1.0.5/references/desk-feature-map.md",
            "--format",
            "json",
        ])
        .output()
        .expect("run skill map");
    assert!(skill_run.status.success());
    let parsed: Value = serde_json::from_slice(&skill_run.stdout).expect("valid json");
    assert_eq!(parsed["ok"], Value::Bool(true));
    assert!(parsed["webControls"].is_null());

    let self_test = Command::new(bin)
        .args(["--repo-root", &root.display().to_string(), "--self-test"])
        .output()
        .expect("run self-test");
    assert!(self_test.status.success());
    let self_test_stdout = String::from_utf8_lossy(&self_test.stdout);
    assert!(self_test_stdout.contains("7/7 disable-to-fail drift probes"));
    assert!(
        self_test_stdout.contains("9/9 web-control probes"),
        "{self_test_stdout}"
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

#[test]
fn reverse_check_rejects_ghost_and_unshrunk_baseline_entries() {
    let fx = Fixture::new("", "", "probe-legacy-action\nprobe-zz-ghost\n");
    let ghost = fx.run(&[]);
    assert_eq!(ghost.status.code(), Some(1));
    assert!(
        stderr_of(&ghost).contains("stale baseline entry `probe-zz-ghost`"),
        "{}",
        stderr_of(&ghost)
    );

    fx.rewrite("", "`testid:probe-legacy-action`\n", CLEAN_BASELINE);
    let unshrunk = fx.run(&[]);
    assert_eq!(unshrunk.status.code(), Some(1));
    assert!(stderr_of(&unshrunk).contains("stale baseline entry `probe-legacy-action`"));

    fx.rewrite("", "", "probe-zz-ghost\nprobe-legacy-action\n");
    let unsorted = fx.run(&[]);
    assert_eq!(unsorted.status.code(), Some(1));
    assert!(stderr_of(&unsorted).contains("entries must be sorted"));
}
