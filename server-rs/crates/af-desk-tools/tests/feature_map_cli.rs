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
const INDIRECT_SOURCE: &str = "function Pick({ testId }: { testId: string }) { return <div data-testid={testId} />; }\nexport const F = () => <Pick testId=\"probe-forwarded\" />;\nexport const T = ({ id }: { id: string }) => <div data-testid={`probe-row-${id}`} />;\n";
const UNFORWARDED_SOURCE: &str = "export const U = () => <Panel testId=\"probe-unforwarded\" />;\n";
const DESK_SYNC_SCRIPT: &str = ".agent-flow/checks/control-desk-sync.sh";
const DESK_SYNC_FIXTURE: &str = ".agent-flow/checks/fixtures/control-desk-sync/positive";

struct Fixture {
    root: PathBuf,
}

fn temp_root() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-fm-webctl-cli-{}-{nanos:x}-{}",
        std::process::id(),
        FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

impl Fixture {
    fn new(extra_source: &str, extra_map: &str, baseline: &str) -> Self {
        let root = temp_root();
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
fn reverse_check_rejects_new_unmapped_action_until_feature_map_cites_it() {
    let fx = Fixture::new("", "", CLEAN_BASELINE);
    let clean = fx.run(&["--format", "json"]);
    assert!(clean.status.success(), "stderr: {}", stderr_of(&clean));
    let parsed: Value = serde_json::from_slice(&clean.stdout).expect("json");
    let web = &parsed["webControls"];
    assert_eq!(web["totalTestids"], 4);
    assert_eq!(web["userActionTestids"], 2);
    assert_eq!(web["displayTestids"], 2);
    assert_eq!(web["mappedUserActionTestids"], 1);
    assert_eq!(web["unmappedUserActionTestids"], 1);
    assert_eq!(web["baselineCount"], 1);

    fx.rewrite(NEW_ACTION_SOURCE, "", CLEAN_BASELINE);
    let unmapped = fx.run(&[]);
    assert_eq!(
        unmapped.status.code(),
        Some(1),
        "stdout: {}",
        stdout_of(&unmapped)
    );
    let err = stderr_of(&unmapped);
    assert!(err.contains("FAIL [web-controls]"), "{err}");
    assert!(
        err.contains("new unmapped user-action control `probe-new-action`"),
        "{err}"
    );

    fx.rewrite(NEW_ACTION_SOURCE, NEW_ACTION_MAP, CLEAN_BASELINE);
    let mapped = fx.run(&[]);
    assert!(mapped.status.success(), "stderr: {}", stderr_of(&mapped));
    assert!(stdout_of(&mapped).contains("PASS [web-controls]: testids=5 user_action=3"));
}

fn missing_values(out: &Output) -> Vec<String> {
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    parsed["missing"]
        .as_array()
        .expect("missing")
        .iter()
        .map(|m| m["value"].as_str().expect("value").to_string())
        .collect()
}

#[test]
fn template_and_forwarded_testids_are_found() {
    let fx = Fixture::new(
        INDIRECT_SOURCE,
        "`testid:probe-forwarded` `testid:probe-row-*`\n",
        CLEAN_BASELINE,
    );
    let out = fx.run(&["--format", "json"]);
    assert_eq!(missing_values(&out), Vec::<String>::new());
    assert!(out.status.success(), "stderr: {}", stderr_of(&out));
}

#[test]
fn absent_template_and_forwarded_testids_still_fail() {
    let fx = Fixture::new(
        INDIRECT_SOURCE,
        "`testid:probe-forwarded-gone` `testid:probe-gone-*` `testid:probe-*` `testid:probe-row-7`\n",
        CLEAN_BASELINE,
    );
    let out = fx.run(&["--format", "json"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        missing_values(&out),
        [
            "probe-forwarded-gone",
            "probe-gone-*",
            "probe-*",
            "probe-row-7"
        ]
    );

    fx.rewrite(
        UNFORWARDED_SOURCE,
        "`testid:probe-unforwarded`\n",
        CLEAN_BASELINE,
    );
    let unforwarded = fx.run(&["--format", "json"]);
    assert_eq!(unforwarded.status.code(), Some(1));
    assert_eq!(missing_values(&unforwarded), ["probe-unforwarded"]);
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir copy");
    for entry in fs::read_dir(from).expect("read fixture") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

#[test]
fn control_desk_sync_reads_indirect_testids_like_the_rust_checker() {
    let repo = repo_root();
    let fx = Fixture { root: temp_root() };
    copy_tree(&repo.join(DESK_SYNC_FIXTURE), &fx.root);
    let web = fx.root.join("app/apps/web/src");
    fs::write(web.join("indirect.tsx"), INDIRECT_SOURCE).expect("write indirect");
    fs::write(web.join("unforwarded.tsx"), UNFORWARDED_SOURCE).expect("write unforwarded");
    let map = fx.root.join("docs/qa/desk-feature-map.md");
    let mut text = fs::read_to_string(&map).expect("read map");
    for cited in [
        "probe-forwarded",
        "probe-row-*",
        "probe-forwarded-gone",
        "probe-gone-*",
        "probe-*",
        "probe-row-7",
        "probe-unforwarded",
    ] {
        text.push_str(&format!("- `testid:{cited}`\n"));
    }
    fs::write(&map, text).expect("write map");

    let out = Command::new(repo.join(DESK_SYNC_SCRIPT))
        .arg(&fx.root)
        .output()
        .expect("run control-desk-sync");
    assert!(out.status.success(), "stderr: {}", stderr_of(&out));
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    let missing: Vec<&str> = parsed["violations"]
        .as_array()
        .expect("violations")
        .iter()
        .map(|v| v["fingerprint"].as_str().expect("fingerprint"))
        .map(|f| f.split_once(":missing:testid:").map_or(f, |(_, id)| id))
        .collect();
    assert_eq!(
        missing,
        [
            "probe-forwarded-gone",
            "probe-gone-*",
            "probe-*",
            "probe-row-7",
            "probe-unforwarded"
        ]
    );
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

#[test]
fn reverse_check_rejects_baseline_growth_against_base_ref() {
    let fx = Fixture::new("", "", CLEAN_BASELINE);
    fx.git(&["init", "-q"]);
    fx.git(&["add", "-A"]);
    fx.git(&["commit", "-q", "-m", "base"]);

    fx.rewrite(
        NEW_ACTION_SOURCE,
        "",
        "probe-legacy-action\nprobe-new-action\n",
    );
    let local = fx.run(&[]);
    assert!(local.status.success(), "stderr: {}", stderr_of(&local));

    let against_base = fx.run(&["--base", "HEAD"]);
    assert_eq!(against_base.status.code(), Some(1));
    let err = stderr_of(&against_base);
    assert!(
        err.contains("baseline grew with `probe-new-action`"),
        "{err}"
    );
    assert!(err.contains("base_baseline=1"), "{err}");

    fx.rewrite("", "`testid:probe-legacy-action`\n", "");
    let shrunk = fx.run(&["--base", "HEAD"]);
    assert!(shrunk.status.success(), "stderr: {}", stderr_of(&shrunk));
    assert!(stdout_of(&shrunk).contains("baseline=0 base_baseline=1"));

    let bad_ref = fx.run(&["--base", "--not-a-ref"]);
    assert_eq!(bad_ref.status.code(), Some(1));
    assert!(stderr_of(&bad_ref).contains("invalid git base ref"));

    assert!(fx.root.join(WEB_CONTROLS_BASELINE).is_file());
}
