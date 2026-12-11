use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::dead_write::{
    DEAD_WRITE_BASELINE_PATH, DEAD_WRITE_RULE, DeadWriteMode, check_dead_writes,
};
use af_adr_lint::lint_diff_text_with_files;
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(prefix: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-dead-write-test-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp repo");
        Self { path }
    }

    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(&full, body).expect("write fixture file");
        full
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn run_lint_cli(args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_af-adr-lint");
    Command::new(bin)
        .args(args)
        .output()
        .expect("run af-adr-lint")
}

fn seed_clean_repo(tmp: &TempRepo) {
    tmp.write(
        "server-rs/crates/af-desk-db/migrations/20260101_init/migration.sql",
        "CREATE TABLE sample_items (\n  id TEXT PRIMARY KEY,\n  title TEXT NOT NULL\n);\n",
    );
    tmp.write(
        "server-rs/crates/af-desk-db/src/settings.rs",
        concat!(
            "use af_adr_lint::dead_write::{DEAD_WRITE_BASELINE_PATH, DEAD_WRITE_RULE, DeadWriteMode, check_dead_writes};
use af_adr_lint::lint_diff_text_with_files;
use serde_json::{Value, json};\n",
            "pub fn default_settings_json() -> Value {\n",
            "    json!({ \"sessions\": { \"autoRetry\": true } })\n",
            "}\n",
            "pub struct SessionsSettingsData {\n",
            "    pub auto_retry: bool,\n",
            "}\n",
            "pub fn read_sessions_settings(settings: &Value) -> SessionsSettingsData {\n",
            "    let auto_retry = settings.get(\"sessions\").and_then(|o| o.get(\"autoRetry\")).and_then(Value::as_bool).unwrap_or(true);\n",
            "    SessionsSettingsData { auto_retry }\n",
            "}\n",
        ),
    );
    tmp.write(
        "server-rs/crates/af-desk-db/src/items.rs",
        concat!(
            "pub fn write_item() -> &'static str {\n",
            "    \"INSERT INTO sample_items (id, title) VALUES (?1, ?2)\"\n",
            "}\n",
            "pub fn read_item() -> &'static str {\n",
            "    \"SELECT id, title FROM sample_items WHERE id = ?1\"\n",
            "}\n",
        ),
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/main.rs",
        concat!(
            "pub fn boot() -> bool {\n",
            "    let _ = af_desk_db::items::write_item();\n",
            "    let _ = af_desk_db::items::read_item();\n",
            "    let s = af_desk_db::settings::read_sessions_settings(&af_desk_db::settings::default_settings_json());\n",
            "    s.auto_retry\n",
            "}\n",
            "fn main() { let _ = boot(); }\n",
        ),
    );
    tmp.write(
        "app/apps/web/src/components/settings/sections-core.tsx",
        "export function S(update: any) { update({ sessions: { autoRetry: true } }); }\n",
    );
    tmp.write(
        "tools/dead-write-baseline.json",
        &serde_json::to_string_pretty(&json!({
            "schemaVersion": 1,
            "items": []
        }))
        .expect("serialize baseline"),
    );
}

#[test]
fn detects_injected_setting_key_db_column_and_test_only_pub_fn_with_mode_parity() {
    let tmp = TempRepo::new("inject-all");
    seed_clean_repo(&tmp);

    tmp.write(
        "server-rs/crates/af-desk-db/migrations/20260101_init/migration.sql",
        "CREATE TABLE sample_items (\n  id TEXT PRIMARY KEY,\n  title TEXT,\n  dead_notes TEXT\n);\n",
    );
    tmp.write(
        "server-rs/crates/af-desk-db/src/settings.rs",
        concat!(
            "use af_adr_lint::dead_write::{DEAD_WRITE_BASELINE_PATH, DEAD_WRITE_RULE, DeadWriteMode, check_dead_writes};
use af_adr_lint::lint_diff_text_with_files;
use serde_json::{Value, json};\n",
            "pub fn default_settings_json() -> Value {\n",
            "    json!({ \"sessions\": { \"autoRetry\": true } })\n",
            "}\n",
            "pub struct SessionsSettingsData {\n",
            "    pub auto_retry: bool,\n",
            "    pub pr_feedback: bool,\n",
            "}\n",
            "pub fn read_sessions_settings(settings: &Value) -> SessionsSettingsData {\n",
            "    let section = settings.get(\"sessions\");\n",
            "    let auto_retry = section.and_then(|o| o.get(\"autoRetry\")).and_then(Value::as_bool).unwrap_or(true);\n",
            "    let pr_feedback = section.and_then(|o| o.get(\"prFeedback\")).and_then(Value::as_bool).unwrap_or(true);\n",
            "    SessionsSettingsData { auto_retry, pr_feedback }\n",
            "}\n",
        ),
    );
    tmp.write(
        "app/apps/web/src/components/settings/sections-core.tsx",
        concat!(
            "export function S(update: any) {\n",
            "  update({ sessions: { autoRetry: true, prFeedback: false } });\n",
            "  update({ utilityModel: { provider: \"auto\" } });\n",
            "}\n",
        ),
    );
    tmp.write(
        "server-rs/crates/af-desk-db/src/items.rs",
        concat!(
            "pub fn write_item() -> &'static str {\n",
            "    \"INSERT INTO sample_items (id, dead_notes) SELECT ?1, ?2\"\n",
            "}\n",
            "pub fn read_item() -> &'static str {\n",
            "    \"SELECT id, title FROM sample_items WHERE id = ?1\"\n",
            "}\n",
        ),
    );
    tmp.write(
        "server-rs/crates/af-desk-db/src/pm_swarm.rs",
        concat!(
            "pub fn approve_pm_plan() {}\n",
            "pub fn consume_pm_plan_approval() {}\n",
            "#[cfg(test)] mod tests {\n",
            "    #[test] fn approval() {\n",
            "        super::approve_pm_plan();\n",
            "        super::consume_pm_plan_approval();\n",
            "    }\n",
            "}\n",
        ),
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/session_runner.rs",
        concat!(
            "pub fn resolve_workflow_step_invocation() {}\n",
            "#[cfg(test)] mod tests {\n",
            "    #[test] fn step() { super::resolve_workflow_step_invocation(); }\n",
            "}\n",
        ),
    );

    let root_str = tmp.path.display().to_string();
    let count_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "count",
        "--dead-write-format",
        "json",
    ]);
    assert!(
        count_out.status.success(),
        "count mode must exit 0: stderr={}",
        String::from_utf8_lossy(&count_out.stderr)
    );
    let count_json: Value =
        serde_json::from_slice(&count_out.stdout).expect("valid count mode json");

    let ratchet_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
        "--dead-write-format",
        "json",
    ]);
    assert_eq!(
        ratchet_out.status.code(),
        Some(1),
        "ratchet mode must fail when new dead writes exist: stdout={}",
        String::from_utf8_lossy(&ratchet_out.stdout)
    );
    let ratchet_json: Value =
        serde_json::from_slice(&ratchet_out.stdout).expect("valid ratchet mode json");

    assert_eq!(
        count_json["violations"], ratchet_json["violations"],
        "count and ratchet modes must report the exact same violation list"
    );

    let keys: Vec<String> = ratchet_json["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .filter_map(|v| v["key"].as_str().map(ToString::to_string))
        .collect();
    for expected in [
        "setting_key:sessions.prFeedback",
        "setting_key:utilityModel.provider",
        "db_column:sample_items.dead_notes",
        "test_only_pub_fn:server-rs/crates/af-desk-server/src/session_runner.rs::resolve_workflow_step_invocation",
        "test_only_pub_fn:server-rs/crates/af-desk-db/src/pm_swarm.rs::approve_pm_plan",
        "test_only_pub_fn:server-rs/crates/af-desk-db/src/pm_swarm.rs::consume_pm_plan_approval",
    ] {
        assert!(
            keys.iter().any(|k| k == expected),
            "missing expected finding {expected} in {keys:?}"
        );
    }
    for live in [
        "setting_key:sessions.autoRetry",
        "db_column:sample_items.id",
        "db_column:sample_items.title",
        "test_only_pub_fn:server-rs/crates/af-desk-db/src/items.rs::write_item",
        "test_only_pub_fn:server-rs/crates/af-desk-db/src/items.rs::read_item",
    ] {
        assert!(
            !keys.iter().any(|k| k == live),
            "false positive {live} in {keys:?}"
        );
    }
}

#[test]
fn shrink_only_ratchet_blocks_baseline_growth_allows_shrinking_and_binds_git_commit() {
    let tmp = TempRepo::new("ratchet-git");
    seed_clean_repo(&tmp);
    tmp.write(
        "server-rs/crates/af-desk-db/src/items.rs",
        concat!(
            "pub fn write_item() -> &'static str {\n",
            "    \"INSERT INTO sample_items (id, title) VALUES (?1, ?2)\"\n",
            "}\n",
            "pub fn read_item() -> &'static str {\n",
            "    \"SELECT id, title FROM sample_items WHERE id = ?1\"\n",
            "}\n",
            "pub fn legacy_dead_fn() -> bool { true }\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn calls_legacy() { assert!(super::legacy_dead_fn()); }\n",
            "}\n",
        ),
    );
    tmp.write(
        "tools/dead-write-baseline.json",
        &serde_json::to_string_pretty(&json!({
            "schemaVersion": 1,
            "items": [
                "test_only_pub_fn:server-rs/crates/af-desk-db/src/items.rs::legacy_dead_fn"
            ]
        }))
        .expect("serialize"),
    );

    commit_fixture(&tmp);
    let head_sha = run_git(&tmp.path, &["rev-parse", "HEAD"]);
    let tree_sha = run_git(&tmp.path, &["rev-parse", "HEAD^{tree}"]);

    let root_str = tmp.path.display().to_string();
    let pass_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
        "--dead-write-format",
        "json",
        "--dead-write-base",
        "main",
    ]);
    assert!(
        pass_out.status.success(),
        "baseline matching repo must pass: stdout={} stderr={}",
        String::from_utf8_lossy(&pass_out.stdout),
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let pass_json: Value = serde_json::from_slice(&pass_out.stdout).expect("valid json");
    assert_eq!(pass_json["commitSha"].as_str(), Some(head_sha.as_str()));
    assert_eq!(pass_json["treeSha"].as_str(), Some(tree_sha.as_str()));

    tmp.write(
        "server-rs/crates/af-desk-db/src/items.rs",
        concat!(
            "pub fn write_item() -> &'static str {\n",
            "    \"INSERT INTO sample_items (id, title) VALUES (?1, ?2)\"\n",
            "}\n",
            "pub fn read_item() -> &'static str {\n",
            "    \"SELECT id, title FROM sample_items WHERE id = ?1\"\n",
            "}\n",
            "pub fn legacy_dead_fn() -> bool { true }\n",
            "pub fn newly_added_dead_fn() -> bool { true }\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn calls_both() { assert!(super::legacy_dead_fn() && super::newly_added_dead_fn()); }\n",
            "}\n",
        ),
    );
    tmp.write(
        "tools/dead-write-baseline.json",
        &serde_json::to_string_pretty(&json!({
            "schemaVersion": 1,
            "items": [
                "test_only_pub_fn:server-rs/crates/af-desk-db/src/items.rs::legacy_dead_fn",
                "test_only_pub_fn:server-rs/crates/af-desk-db/src/items.rs::newly_added_dead_fn"
            ]
        }))
        .expect("serialize"),
    );

    let grow_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
        "--dead-write-format",
        "json",
        "--dead-write-base",
        "main",
    ]);
    assert_eq!(
        grow_out.status.code(),
        Some(1),
        "growing dead-write baseline against --base must fail shrink-only check"
    );

    tmp.write(
        "server-rs/crates/af-desk-db/src/items.rs",
        concat!(
            "pub fn write_item() -> &'static str {\n",
            "    \"INSERT INTO sample_items (id, title) VALUES (?1, ?2)\"\n",
            "}\n",
            "pub fn read_item() -> &'static str {\n",
            "    \"SELECT id, title FROM sample_items WHERE id = ?1\"\n",
            "}\n",
        ),
    );
    tmp.write(
        "tools/dead-write-baseline.json",
        &serde_json::to_string_pretty(&json!({
            "schemaVersion": 1,
            "items": []
        }))
        .expect("serialize"),
    );

    let shrink_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
        "--dead-write-format",
        "json",
        "--dead-write-base",
        "main",
    ]);
    assert!(
        shrink_out.status.success(),
        "shrinking dead-write baseline must pass: stdout={} stderr={}",
        String::from_utf8_lossy(&shrink_out.stdout),
        String::from_utf8_lossy(&shrink_out.stderr)
    );
}

#[test]
fn fails_closed_on_missing_or_malformed_baseline_and_missing_scan_roots() {
    let tmp = TempRepo::new("fail-closed");
    seed_clean_repo(&tmp);
    fs::remove_file(tmp.path.join("tools/dead-write-baseline.json")).expect("remove baseline");

    let root_str = tmp.path.display().to_string();
    let missing_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
    ]);
    assert_eq!(
        missing_out.status.code(),
        Some(1),
        "missing baseline in ratchet mode must fail closed with exit 1: stderr={}",
        String::from_utf8_lossy(&missing_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&missing_out.stderr).contains("dead-write-baseline.json"),
        "stderr={}",
        String::from_utf8_lossy(&missing_out.stderr)
    );

    tmp.write("tools/dead-write-baseline.json", "{invalid json");
    let bad_json_out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
    ]);
    assert_eq!(
        bad_json_out.status.code(),
        Some(1),
        "malformed baseline in ratchet mode must fail closed with exit 1: stderr={}",
        String::from_utf8_lossy(&bad_json_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&bad_json_out.stderr).contains("dead-write-baseline.json"),
        "stderr={}",
        String::from_utf8_lossy(&bad_json_out.stderr)
    );

    let empty = TempRepo::new("missing-roots");
    let empty_str = empty.path.display().to_string();
    let no_roots_out = run_lint_cli(&[
        "--repo-root",
        &empty_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "count",
    ]);
    assert_eq!(
        no_roots_out.status.code(),
        Some(2),
        "missing scan roots must fail closed even in count mode: stderr={}",
        String::from_utf8_lossy(&no_roots_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&no_roots_out.stderr).contains("required dead-write scan root"),
        "stderr={}",
        String::from_utf8_lossy(&no_roots_out.stderr)
    );
}

#[test]
fn real_repo_matches_dead_write_baseline() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root");
    assert_repo_matches_dead_write_baseline(repo_root);
}

#[test]
fn audit_accepts_a_repo_with_no_remaining_dead_writes() {
    let tmp = TempRepo::new("empty-baseline");
    seed_clean_repo(&tmp);
    assert_repo_matches_dead_write_baseline(&tmp.path);
}

fn assert_repo_matches_dead_write_baseline(repo_root: &Path) {
    let root_str = repo_root.display().to_string();

    let out = run_lint_cli(&[
        "--repo-root",
        &root_str,
        "--check-dead-writes",
        "--dead-write-mode",
        "ratchet",
        "--dead-write-format",
        "json",
    ]);
    assert!(
        out.status.success(),
        "ratchet check failed for {root_str}: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(parsed["violations"], json!([]));
    assert_eq!(parsed["newFindings"], json!([]));
    assert_eq!(parsed["removedBaselineItems"], json!([]));
}

fn commit_fixture(tmp: &TempRepo) {
    run_git(&tmp.path, &["init", "-q", "-b", "main"]);
    run_git(&tmp.path, &["config", "user.email", "test@example.com"]);
    run_git(&tmp.path, &["config", "user.name", "Test"]);
    run_git(&tmp.path, &["add", "."]);
    run_git(&tmp.path, &["commit", "-q", "-m", "base"]);
}

#[test]
fn diff_count_keeps_diff_rules_and_prints_counts_in_both_formats() {
    let tmp = TempRepo::new("dispatch");
    seed_clean_repo(&tmp);
    tmp.write("regression.rs", "fn example() {}\n");
    commit_fixture(&tmp);
    tmp.write("regression.rs", "// forbidden\nfn example() {}\n");
    for format in ["json", "text"] {
        let out = run_lint_cli(&[
            "--repo-root",
            tmp.path.to_str().unwrap(),
            "--base",
            "HEAD",
            "--check-dead-writes",
            "--dead-write-mode",
            "count",
            "--dead-write-format",
            format,
        ]);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("regression.rs:1"));
        if format == "text" {
            assert!(String::from_utf8_lossy(&out.stdout).contains("[mode=count]: total=0"));
        } else {
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["counts"]["total"], 0);
        }
    }
}

#[test]
fn shrink_only_compares_relative_and_absolute_baseline_spellings() {
    let tmp = TempRepo::new("baseline-path");
    seed_clean_repo(&tmp);
    commit_fixture(&tmp);
    let path = tmp.write(
        DEAD_WRITE_BASELINE_PATH,
        r#"{"schemaVersion":1,"items":["setting_key:new"]}"#,
    );
    for spelling in [path.to_str().unwrap(), "./tools/dead-write-baseline.json"] {
        let report =
            check_dead_writes(&tmp.path, DeadWriteMode::Ratchet, spelling, Some("HEAD")).unwrap();
        assert_eq!(report.violations.len(), 1, "{spelling}");
        assert_eq!(report.violations[0].path, DEAD_WRITE_BASELINE_PATH);
    }
}

#[test]
fn shrink_only_blocks_deletion_and_both_rename_directions() {
    let tmp = TempRepo::new("baseline-status");
    seed_clean_repo(&tmp);
    commit_fixture(&tmp);
    for action in ["delete", "away", "onto"] {
        run_git(&tmp.path, &["reset", "--hard", "HEAD"]);
        match action {
            "delete" => {
                run_git(&tmp.path, &["rm", DEAD_WRITE_BASELINE_PATH]);
            }
            "away" => {
                run_git(&tmp.path, &["mv", DEAD_WRITE_BASELINE_PATH, "moved.json"]);
            }
            _ => {
                run_git(&tmp.path, &["mv", DEAD_WRITE_BASELINE_PATH, "moved.json"]);
                run_git(&tmp.path, &["commit", "-qm", "move"]);
                run_git(&tmp.path, &["mv", "moved.json", DEAD_WRITE_BASELINE_PATH]);
            }
        }
        let patch = run_git(&tmp.path, &["diff", "--cached"]);
        assert!(
            lint_diff_text_with_files(&patch, &Default::default(), false)
                .iter()
                .any(|v| v.rule == DEAD_WRITE_RULE),
            "{action}"
        );
        let out = run_lint_cli(&["--repo-root", tmp.path.to_str().unwrap(), "--staged"]);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(DEAD_WRITE_RULE),
            "{action}"
        );
    }
}

#[test]
fn shrink_only_uses_patch_contents_for_range_file_and_memory() {
    let tmp = TempRepo::new("baseline-patch");
    seed_clean_repo(&tmp);
    commit_fixture(&tmp);
    tmp.write(
        DEAD_WRITE_BASELINE_PATH,
        r#"{"schemaVersion":1,"items":["setting_key:new"]}"#,
    );
    run_git(&tmp.path, &["commit", "-qam", "grow"]);
    for (range, growth) in [("HEAD^..HEAD", true), ("HEAD..HEAD^", false)] {
        let patch = run_git(&tmp.path, &["diff", range]);
        let path = tmp.write("input.patch", &patch);
        let hits = lint_diff_text_with_files(&patch, &Default::default(), false);
        assert_eq!(hits.iter().any(|v| v.rule == DEAD_WRITE_RULE), growth);
        for args in [["--diff", range], ["--diff-file", path.to_str().unwrap()]] {
            let out = run_lint_cli(&["--repo-root", tmp.path.to_str().unwrap(), args[0], args[1]]);
            assert_eq!(
                String::from_utf8_lossy(&out.stderr).contains(DEAD_WRITE_RULE),
                growth
            );
        }
    }
}

#[test]
fn settings_reader_matches_candidate_with_four_parts() {
    let tmp = TempRepo::new("settings-reader");
    seed_clean_repo(&tmp);
    tmp.write(
        "server-rs/crates/af-desk-db/src/settings.rs",
        r#"
pub fn read_nested() { consume(["sessions", "nested", "reader", "leaf"]); }
pub fn default_settings_json() -> Value { json!({"sessions":{"nested":{"reader":{"leaf":true}}}}) }
"#,
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/main.rs",
        "fn main() { read_nested(); }",
    );
    let report = check_dead_writes(
        &tmp.path,
        DeadWriteMode::Count,
        DEAD_WRITE_BASELINE_PATH,
        None,
    )
    .unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.key == "setting_key:sessions.nested.reader.leaf")
    );
}

#[test]
fn combined_ratchet_reports_each_added_baseline_item_once() {
    let tmp = TempRepo::new("ratchet-dedup");
    seed_clean_repo(&tmp);
    commit_fixture(&tmp);
    tmp.write(
        DEAD_WRITE_BASELINE_PATH,
        r#"{"schemaVersion":1,"items":["setting_key:extra"]}"#,
    );
    let out = run_lint_cli(&[
        "--repo-root",
        tmp.path.to_str().unwrap(),
        "--base",
        "HEAD",
        "--check-dead-writes",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr)
            .matches("baseline entry 'setting_key:extra'")
            .count(),
        1
    );
}
