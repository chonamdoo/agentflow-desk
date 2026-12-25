#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::settings_effect_gate::{
    DEFAULT_SETTINGS_SOURCE_PATH, GateOptions, PENDING_PATH, REGISTRY_PATH, check_repo,
    check_repo_with_options, extract_persisted_settings_keys, run_cli,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("workspace root")
}

fn locate_vitest_bin() -> PathBuf {
    let root = workspace_root();
    let local = root.join("app/node_modules/.bin/vitest");
    if local.is_file() {
        return local;
    }
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        && out.status.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let common_dir = PathBuf::from(&raw);
        let abs_common = if common_dir.is_absolute() {
            common_dir
        } else {
            root.join(common_dir)
        };
        if let Some(main_root) = abs_common.parent() {
            let candidate = main_root.join("app/node_modules/.bin/vitest");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    panic!("vitest binary not found under workspace or git common dir");
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-g3-{label}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_cargo_fixture_repo(root: &Path) {
    let ws_toml = root.join("server-rs/Cargo.toml");
    fs::create_dir_all(ws_toml.parent().expect("parent")).expect("mkdir");
    fs::write(
        &ws_toml,
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/sample-crate\"]\n",
    )
    .expect("write workspace Cargo.toml");

    let crate_toml = root.join("server-rs/crates/sample-crate/Cargo.toml");
    fs::create_dir_all(crate_toml.parent().expect("parent")).expect("mkdir");
    fs::write(
        &crate_toml,
        "[package]\nname = \"sample-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write crate Cargo.toml");

    fs::write(
        root.join("server-rs/Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"sample-crate\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.lock");

    let settings_file = root.join(DEFAULT_SETTINGS_SOURCE_PATH);
    fs::create_dir_all(settings_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &settings_file,
        r#"
pub fn default_settings_json() -> &'static str {
    json!({
        "alpha": true,
        "nested": {
            "enabled": false
        },
        "legacyFlag": false
    })
}
"#,
    )
    .expect("write settings.rs");

    let lib_file = root.join("server-rs/crates/sample-crate/src/lib.rs");
    fs::create_dir_all(lib_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &lib_file,
        r#"
pub fn apply_alpha(enabled: bool) -> bool {
    enabled
}

#[cfg(test)]
mod tests {
    #[test]
    fn toggling_alpha_changes_result() {
        assert!(super::apply_alpha(true));
        assert!(!super::apply_alpha(false));
    }
}
"#,
    )
    .expect("write lib.rs");

    let e2e_file = root.join("server-rs/crates/sample-crate/tests/sample_e2e.rs");
    fs::create_dir_all(e2e_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &e2e_file,
        r#"
#[test]
fn toggling_nested_enabled_changes_behavior() {
    assert_ne!(true, false);
}
"#,
    )
    .expect("write sample_e2e.rs");

    let registry_file = root.join(REGISTRY_PATH);
    fs::create_dir_all(registry_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &registry_file,
        r#"{
  "schemaSource": "server-rs/crates/af-desk-db/src/settings.rs",
  "schemaFunction": "default_settings_json",
  "entries": [
    {
      "key": "alpha",
      "status": "verified",
      "consumerPath": "server-rs/crates/sample-crate/src/lib.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorRunner": "cargo",
      "behaviorPackage": "sample-crate",
      "behaviorTargetKind": "lib",
      "behaviorTestPath": "server-rs/crates/sample-crate/src/lib.rs",
      "behaviorTestId": "tests::toggling_alpha_changes_result"
    },
    {
      "key": "nested.enabled",
      "status": "verified",
      "consumerPath": "server-rs/crates/sample-crate/src/lib.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorRunner": "cargo",
      "behaviorPackage": "sample-crate",
      "behaviorTargetKind": "test",
      "behaviorTargetName": "sample_e2e",
      "behaviorTestPath": "server-rs/crates/sample-crate/tests/sample_e2e.rs",
      "behaviorTestId": "toggling_nested_enabled_changes_behavior"
    },
    {
      "key": "legacyFlag",
      "status": "pending",
      "gId": "G3-001",
      "reason": "no_runtime_consumer_or_behavior_test"
    }
  ]
}
"#,
    )
    .expect("write registry");

    let pending_file = root.join(PENDING_PATH);
    fs::write(
        &pending_file,
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\n",
    )
    .expect("write pending");
}

fn write_vitest_fixture_repo(root: &Path) {
    let settings_file = root.join(DEFAULT_SETTINGS_SOURCE_PATH);
    fs::create_dir_all(settings_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &settings_file,
        r#"
pub fn default_settings_json() -> &'static str {
    json!({
        "alpha": true,
        "beta": false
    })
}
"#,
    )
    .expect("write settings.rs");

    let prod_file = root.join("app/src/consumer.ts");
    fs::create_dir_all(prod_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &prod_file,
        "export function applyAlpha(v: boolean): boolean { return v; }\nexport function applyBeta(v: boolean): boolean { return !v; }\n",
    )
    .expect("write consumer.ts");

    let cfg_file = root.join("app/vitest.config.mjs");
    fs::write(
        &cfg_file,
        "export default { test: { passWithNoTests: true } };\n",
    )
    .expect("write vitest config");

    let test_file = root.join("app/tests/sample.test.mjs");
    fs::create_dir_all(test_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &test_file,
        "import { describe, expect, test } from 'vitest';\ntest('applies alpha', () => { expect(true).toBe(true); });\ndescribe('suite', () => {\n  test('nested beta', () => { expect(1).toBe(1); });\n});\n",
    )
    .expect("write sample.test.mjs");

    let registry_file = root.join(REGISTRY_PATH);
    fs::create_dir_all(registry_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &registry_file,
        r#"{
  "schemaSource": "server-rs/crates/af-desk-db/src/settings.rs",
  "schemaFunction": "default_settings_json",
  "entries": [
    {
      "key": "alpha",
      "status": "verified",
      "consumerPath": "app/src/consumer.ts",
      "consumerSymbol": "applyAlpha",
      "behaviorRunner": "vitest",
      "behaviorTestPath": "app/tests/sample.test.mjs",
      "behaviorTestId": "applies alpha"
    },
    {
      "key": "beta",
      "status": "verified",
      "consumerPath": "app/src/consumer.ts",
      "consumerSymbol": "applyBeta",
      "behaviorRunner": "vitest",
      "behaviorTestPath": "app/tests/sample.test.mjs",
      "behaviorTestId": "suite nested beta"
    }
  ]
}
"#,
    )
    .expect("write registry");

    fs::write(root.join(PENDING_PATH), "").expect("write pending");
}

fn write_batch_fixture(root: &Path, package: &str, test_source: &str, test_ids: &[&str]) {
    write_cargo_fixture_repo(root);
    fs::write(
        root.join("server-rs/crates/sample-crate/Cargo.toml"),
        format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    )
    .expect("write batch Cargo.toml");
    fs::write(
        root.join("server-rs/Cargo.lock"),
        format!("version = 4\n\n[[package]]\nname = \"{package}\"\nversion = \"0.1.0\"\n"),
    )
    .expect("write batch Cargo.lock");
    let keys: String = (0..test_ids.len())
        .map(|i| format!("\"k{i}\": true,"))
        .collect();
    fs::write(
        root.join(DEFAULT_SETTINGS_SOURCE_PATH),
        format!("pub fn default_settings_json() {{ json!({{ {keys} }}) }}\n"),
    )
    .expect("write batch settings");
    let entries: Vec<serde_json::Value> = test_ids
        .iter()
        .enumerate()
        .map(|(i, test_id)| {
            serde_json::json!({
                "key": format!("k{i}"),
                "status": "verified",
                "consumerPath": "server-rs/crates/sample-crate/src/lib.rs",
                "consumerSymbol": "apply_alpha",
                "behaviorRunner": "cargo",
                "behaviorPackage": package,
                "behaviorTargetKind": "test",
                "behaviorTargetName": "sample_e2e",
                "behaviorTestPath": "server-rs/crates/sample-crate/tests/sample_e2e.rs",
                "behaviorTestId": test_id
            })
        })
        .collect();
    let registry = serde_json::json!({
        "schemaSource": DEFAULT_SETTINGS_SOURCE_PATH,
        "schemaFunction": "default_settings_json",
        "entries": entries
    });
    fs::write(root.join(REGISTRY_PATH), registry.to_string()).expect("write batch registry");
    fs::write(root.join(PENDING_PATH), "").expect("write batch pending");
    fs::write(
        root.join("server-rs/crates/sample-crate/tests/sample_e2e.rs"),
        test_source,
    )
    .expect("write batch tests");
}

fn git_ok(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn listed_test_binaries() -> Option<af_desk_tools::test_binaries::TestBinaries> {
    std::env::var_os("AFDESK_TEST_BINARIES").map(|files| {
        af_desk_tools::test_binaries::TestBinaries::load(
            &files,
            std::env::var_os("AFDESK_TEST_BINARIES_TREE").as_deref(),
            &workspace_root(),
        )
        .expect("AFDESK_TEST_BINARIES")
    })
}

#[test]
fn live_workspace_settings_effect_gate_passes() {
    let root = workspace_root();
    let report = af_desk_tools::settings_effect_gate::check_repo_with_test_binaries(
        &root,
        &GateOptions::default(),
        listed_test_binaries().as_ref(),
    );
    assert!(report.ok, "expected pass, errors: {:?}", report.errors);
    let registry: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join(REGISTRY_PATH)).expect("read registry"))
            .expect("parse registry");
    let entries = registry["entries"].as_array().expect("registry entries");
    let cargo_tests: BTreeSet<[Option<&str>; 4]> = entries
        .iter()
        .filter(|entry| entry["behaviorRunner"] == "cargo")
        .map(|entry| {
            [
                "behaviorPackage",
                "behaviorTargetKind",
                "behaviorTargetName",
                "behaviorTestId",
            ]
            .map(|field| entry[field].as_str())
        })
        .collect();
    assert!(
        report.total_keys >= 27,
        "persisted settings disappeared: {}",
        report.total_keys
    );
    assert_eq!(report.total_keys, entries.len());
    assert_eq!(report.verified_count, entries.len());
    assert_eq!(report.pending_count, 0);
    assert_eq!(report.executed_rust_tests, cargo_tests.len());
    assert_eq!(report.executed_js_tests, 0);
}

#[test]
fn cli_reports_json_and_rejects_bad_flags() {
    let tmp = TempDir::new("cli-json");
    write_cargo_fixture_repo(&tmp.path);

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_cli(
        &[
            "--repo-root".to_string(),
            tmp.path.display().to_string(),
            "--json".to_string(),
        ],
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["totalKeys"], 3);
    assert_eq!(parsed["verifiedCount"], 2);
    assert_eq!(parsed["pendingCount"], 1);
    assert_eq!(parsed["executedRustTests"], 2);
    assert_eq!(parsed["executedJsTests"], 0);

    let mut out_bad = Vec::new();
    let mut err_bad = Vec::new();
    assert_eq!(
        run_cli(&["--bogus".to_string()], &mut out_bad, &mut err_bad),
        2
    );
    assert_eq!(
        run_cli(&["--vitest-bin".to_string()], &mut out_bad, &mut err_bad),
        2
    );
    assert_eq!(
        run_cli(&["--help".to_string()], &mut out_bad, &mut err_bad),
        0
    );
}

#[test]
fn schema_extractor_handles_rust_expressions_comments_chars_and_empty_objects() {
    let sample = concat!(
        "pub fn default_settings_json() -> Value {\n",
        "    let _c = '\"';\n",
        "    let _r = r#\"}\"#;\n",
        "    json!({\n",
        "        \"a\": 1,\n",
        "        \"b\": {\n",
        "            \"c\": SOME_CONST,\n",
        "            \"d\": serde_json::to_value(Foo::default()).unwrap_or_else(|_| json!({}))\n",
        "        },\n",
        "        \"commentedNested\": {\n",
        "            \"x\": true\n",
        "        } /* ",
        "trailing comment",
        " */,\n",
        "        \"emptyObj\": {}\n",
        "    })\n",
        "}\n",
    );
    let keys = extract_persisted_settings_keys(sample).expect("extract");
    let expected: Vec<&str> = vec!["a", "b.c", "b.d", "commentedNested.x", "emptyObj"];
    let actual: Vec<&str> = keys.iter().map(String::as_str).collect();
    assert_eq!(actual, expected);
}

#[test]
fn cargo_runner_proof_rejects_cfg_any_ignored_failing_and_mismatched_id() {
    let tmp = TempDir::new("cargo-runner");
    write_cargo_fixture_repo(&tmp.path);

    let pass_report = check_repo(&tmp.path, None);
    assert!(pass_report.ok, "errors: {:?}", pass_report.errors);
    assert_eq!(pass_report.executed_rust_tests, 2);

    let e2e_file = tmp
        .path
        .join("server-rs/crates/sample-crate/tests/sample_e2e.rs");

    fs::write(
        &e2e_file,
        "#[cfg(any())]\n#[test]\nfn toggling_nested_enabled_changes_behavior() {}\n",
    )
    .expect("write cfg(any)");
    let cfg_any_report = check_repo(&tmp.path, None);
    assert!(!cfg_any_report.ok);

    fs::write(
        &e2e_file,
        "#[test]\n#[ignore]\nfn toggling_nested_enabled_changes_behavior() {}\n",
    )
    .expect("write ignored");
    let ignored_report = check_repo(&tmp.path, None);
    assert!(!ignored_report.ok);

    fs::write(
        &e2e_file,
        "#[test]\nfn toggling_nested_enabled_changes_behavior() { panic!(\"boom\"); }\n",
    )
    .expect("write failing");
    let failing_report = check_repo(&tmp.path, None);
    assert!(!failing_report.ok);

    fs::write(
        &e2e_file,
        "#[test]\nfn different_test_name() { assert!(true); }\n",
    )
    .expect("write mismatched");
    let mismatch_report = check_repo(&tmp.path, None);
    assert!(!mismatch_report.ok);
}

const PREFIX_NAMED_TESTS: &str = r#"
fn record() {
    use std::io::Write;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/pids.txt");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("open pids");
    file.write_all(format!("{}\n", std::process::id()).as_bytes())
        .expect("record pid");
}

#[test]
fn alpha() {
    record();
    print!("no trailing newline");
}

#[test]
fn alpha_more() {
    record();
    println!("test alpha_more ... ok");
    panic!("alpha_more boom");
}

#[test]
fn beta() {
    record();
    println!("test beta ... ok");
    panic!("beta boom");
}

#[test]
fn beta_more() {
    record();
}

#[test]
fn alpha_unregistered() {
    panic!("exact filter must not run this");
}
"#;

#[test]
fn batched_tests_share_one_process_and_report_only_the_failing_prefix_names() {
    let tmp = TempDir::new("batch-prefix");
    write_batch_fixture(
        &tmp.path,
        "batch-prefix-crate",
        PREFIX_NAMED_TESTS,
        &["alpha", "alpha_more", "beta", "beta_more"],
    );

    let report = check_repo(&tmp.path, None);
    assert_eq!(report.executed_rust_tests, 4);
    let [alpha_more, beta] = report.errors.as_slice() else {
        panic!("expected two failures, got {:?}", report.errors);
    };
    assert!(
        alpha_more.starts_with("key `k1` test `alpha_more` failed: cargo exited"),
        "{alpha_more}"
    );
    assert!(alpha_more.contains("alpha_more boom"), "{alpha_more}");
    assert!(
        beta.starts_with("key `k2` test `beta` failed: cargo exited"),
        "{beta}"
    );
    assert!(beta.contains("beta boom"), "{beta}");

    let pids = fs::read_to_string(tmp.path.join("server-rs/crates/sample-crate/pids.txt"))
        .expect("read pids");
    assert_eq!(pids.lines().count(), 4);
    assert!(
        pids.lines().all(|pid| Some(pid) == pids.lines().next()),
        "one test process for the whole batch: {pids}"
    );
}

#[test]
fn batch_names_ignored_and_absent_tests_and_fails_every_test_on_compile_error() {
    let tmp = TempDir::new("batch-ignored");
    write_batch_fixture(
        &tmp.path,
        "batch-ignored-crate",
        "#[test]\nfn kept() {}\n\n#[test]\n#[ignore]\nfn skipped() {}\n",
        &["kept", "skipped", "absent"],
    );

    let report = check_repo(&tmp.path, None);
    assert_eq!(
        report.errors,
        [
            "key `k1` test `skipped` failed: missing `test skipped ... ok`",
            "key `k2` test `absent` failed: missing `test absent ... ok`",
        ]
    );

    fs::write(
        tmp.path
            .join("server-rs/crates/sample-crate/tests/sample_e2e.rs"),
        "#[test]\nfn kept() { let broken: u8 = \"text\"; }\n",
    )
    .expect("write uncompilable tests");
    let broken = check_repo(&tmp.path, None);
    assert_eq!(broken.errors.len(), 3, "{:?}", broken.errors);
    assert!(
        broken.errors.iter().all(|e| e.contains("cargo exited")),
        "{:?}",
        broken.errors
    );
}

#[test]
fn vitest_runner_proof_rejects_skip_todo_ctx_skip_literal_and_mismatch() {
    let vitest_bin = locate_vitest_bin();
    let tmp = TempDir::new("vitest-runner");
    write_vitest_fixture_repo(&tmp.path);

    let opts = GateOptions {
        base_ref: None,
        vitest_bin: Some(vitest_bin.clone()),
    };
    let pass_report = check_repo_with_options(&tmp.path, &opts);
    assert!(pass_report.ok, "errors: {:?}", pass_report.errors);
    assert_eq!(pass_report.executed_js_tests, 2);

    let mut cli_out = Vec::new();
    let mut cli_err = Vec::new();
    let cli_code = run_cli(
        &[
            "--repo-root".to_string(),
            tmp.path.display().to_string(),
            "--vitest-bin".to_string(),
            vitest_bin.display().to_string(),
            "--json".to_string(),
        ],
        &mut cli_out,
        &mut cli_err,
    );
    assert_eq!(cli_code, 0, "stderr: {}", String::from_utf8_lossy(&cli_err));

    let test_file = tmp.path.join("app/tests/sample.test.mjs");

    fs::write(
        &test_file,
        "import { describe, expect, test } from 'vitest';\ntest.skip('applies alpha', () => { expect(true).toBe(true); });\ndescribe('suite', () => {\n  test('nested beta', () => { expect(1).toBe(1); });\n});\n",
    )
    .expect("write test.skip");
    assert!(!check_repo_with_options(&tmp.path, &opts).ok);

    fs::write(
        &test_file,
        "import { describe, expect, test } from 'vitest';\ntest.todo('applies alpha');\ndescribe('suite', () => {\n  test('nested beta', () => { expect(1).toBe(1); });\n});\n",
    )
    .expect("write test.todo");
    assert!(!check_repo_with_options(&tmp.path, &opts).ok);

    fs::write(
        &test_file,
        "import { describe, expect, test } from 'vitest';\ntest('applies alpha', (ctx) => { ctx.skip(); });\ndescribe('suite', () => {\n  test('nested beta', () => { expect(1).toBe(1); });\n});\n",
    )
    .expect("write ctx.skip");
    assert!(!check_repo_with_options(&tmp.path, &opts).ok);

    fs::write(
        &test_file,
        "export const decoyA = 'applies alpha';\nexport const decoyB = 'suite nested beta';\n",
    )
    .expect("write string literal only");
    assert!(!check_repo_with_options(&tmp.path, &opts).ok);

    fs::write(
        &test_file,
        "import { test, expect } from 'vitest';\ntest('other name', () => { expect(true).toBe(true); });\n",
    )
    .expect("write mismatched id");
    assert!(!check_repo_with_options(&tmp.path, &opts).ok);
}

#[test]
fn registry_tampering_missing_key_stale_pending_and_test_consumer_rejected() {
    let tmp = TempDir::new("tamper");
    write_cargo_fixture_repo(&tmp.path);

    let settings_file = tmp.path.join(DEFAULT_SETTINGS_SOURCE_PATH);
    let orig_settings = fs::read_to_string(&settings_file).expect("read settings");
    fs::write(
        &settings_file,
        orig_settings.replace(
            "\"legacyFlag\": false",
            "\"legacyFlag\": false,\n        \"brandNewKnob\": true",
        ),
    )
    .expect("add unregistered key");
    let unreg_report = check_repo(&tmp.path, None);
    assert!(!unreg_report.ok);
    assert!(
        unreg_report
            .errors
            .iter()
            .any(|e| e.contains("unregistered persisted setting `brandNewKnob`")),
        "{:?}",
        unreg_report.errors
    );
    fs::write(&settings_file, &orig_settings).expect("restore settings");

    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\nG3-002\talpha\tstale\n",
    )
    .expect("write stale pending");
    let stale_report = check_repo(&tmp.path, None);
    assert!(!stale_report.ok);
    assert!(
        stale_report
            .errors
            .iter()
            .any(|e| e.contains("stale allowlist entry `G3-002`")),
        "{:?}",
        stale_report.errors
    );
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\n",
    )
    .expect("restore pending");

    let reg_file = tmp.path.join(REGISTRY_PATH);
    let orig_reg = fs::read_to_string(&reg_file).expect("read reg");
    fs::write(
        &reg_file,
        orig_reg.replace(
            "\"consumerPath\": \"server-rs/crates/sample-crate/src/lib.rs\"",
            "\"consumerPath\": \"server-rs/crates/sample-crate/tests/sample_e2e.rs\"",
        ),
    )
    .expect("use test file as consumerPath");
    let test_consumer_report = check_repo(&tmp.path, None);
    assert!(!test_consumer_report.ok);
    fs::write(&reg_file, &orig_reg).expect("restore reg");

    let lib_file = tmp.path.join("server-rs/crates/sample-crate/src/lib.rs");
    fs::write(
        &lib_file,
        r#"
pub fn decoy() -> &'static str {
    "apply_alpha"
}

#[cfg(test)]
fn apply_alpha(enabled: bool) -> bool {
    enabled
}

#[cfg(test)]
mod tests {
    #[test]
    fn toggling_alpha_changes_result() {
        assert!(super::apply_alpha(true));
    }
}
"#,
    )
    .expect("move consumer into cfg(test)");
    let cfg_consumer_report = check_repo(&tmp.path, None);
    assert!(!cfg_consumer_report.ok);
}

#[test]
fn pending_numeric_collision_sort_symlink_and_shrink_only_rejected() {
    let tmp = TempDir::new("collisions-sec");
    write_cargo_fixture_repo(&tmp.path);

    let settings_file = tmp.path.join(DEFAULT_SETTINGS_SOURCE_PATH);
    let orig_settings = fs::read_to_string(&settings_file).expect("read");
    fs::write(
        &settings_file,
        orig_settings.replace(
            "\"legacyFlag\": false",
            "\"legacyFlag\": false,\n        \"gExtra\": false",
        ),
    )
    .expect("add gExtra");

    let reg_file = tmp.path.join(REGISTRY_PATH);
    let orig_reg = fs::read_to_string(&reg_file).expect("read reg");
    fs::write(
        &reg_file,
        orig_reg.replace(
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    }",
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    },\n    {\n      \"key\": \"gExtra\",\n      \"status\": \"pending\",\n      \"gId\": \"G3-0001\",\n      \"reason\": \"dup\"\n    }",
        ),
    )
    .expect("write G3-0001 collision in reg");
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\nG3-0001\tgExtra\tdup\n",
    )
    .expect("write G3-0001 collision in pending");
    let collision_report = check_repo(&tmp.path, None);
    assert!(!collision_report.ok);
    assert!(
        collision_report
            .errors
            .iter()
            .any(|e| e.contains("duplicate numeric pending")),
        "{:?}",
        collision_report.errors
    );

    fs::write(&settings_file, &orig_settings).expect("restore settings");
    fs::write(&reg_file, &orig_reg).expect("restore reg");
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\n",
    )
    .expect("restore pending");

    fs::write(
        &reg_file,
        orig_reg.replace(
            "\"consumerPath\": \"server-rs/crates/sample-crate/src/lib.rs\"",
            "\"consumerPath\": \"../outside.rs\"",
        ),
    )
    .expect("write traversal");
    assert!(!check_repo(&tmp.path, None).ok);

    #[cfg(unix)]
    {
        fs::write(&reg_file, &orig_reg).expect("restore reg");
        let outside = TempDir::new("outside");
        let outside_file = outside.path.join("evil.rs");
        fs::write(&outside_file, "pub fn apply_alpha() {}").expect("write outside");
        let consumer_link = tmp
            .path
            .join("server-rs/crates/sample-crate/src/consumer_link.rs");
        std::os::unix::fs::symlink(&outside_file, &consumer_link).expect("symlink consumer");
        fs::write(
            &reg_file,
            orig_reg.replace(
                "\"consumerPath\": \"server-rs/crates/sample-crate/src/lib.rs\"",
                "\"consumerPath\": \"server-rs/crates/sample-crate/src/consumer_link.rs\"",
            ),
        )
        .expect("set symlink consumerPath");
        assert!(!check_repo(&tmp.path, None).ok);

        fs::write(&reg_file, &orig_reg).expect("restore reg");
        let test_link = tmp
            .path
            .join("server-rs/crates/sample-crate/tests/sample_link.rs");
        std::os::unix::fs::symlink(&outside_file, &test_link).expect("symlink test");
        fs::write(
            &reg_file,
            orig_reg.replace(
                "\"behaviorTestPath\": \"server-rs/crates/sample-crate/tests/sample_e2e.rs\"",
                "\"behaviorTestPath\": \"server-rs/crates/sample-crate/tests/sample_link.rs\"",
            ),
        )
        .expect("set symlink behaviorTestPath");
        assert!(!check_repo(&tmp.path, None).ok);
    }

    fs::write(&reg_file, &orig_reg).expect("restore reg");
    git_ok(&tmp.path, &["init", "-b", "main"]);
    git_ok(&tmp.path, &["config", "user.email", "test@example.com"]);
    git_ok(&tmp.path, &["config", "user.name", "Test"]);
    git_ok(&tmp.path, &["add", "."]);
    git_ok(&tmp.path, &["commit", "-m", "base"]);

    assert!(!check_repo(&tmp.path, Some("--upload-pack=evil")).ok);

    fs::write(
        &settings_file,
        orig_settings.replace(
            "\"legacyFlag\": false",
            "\"legacyFlag\": false,\n        \"newUnwired\": false",
        ),
    )
    .expect("add unwired");
    fs::write(
        &reg_file,
        orig_reg.replace(
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    }",
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    },\n    {\n      \"key\": \"newUnwired\",\n      \"status\": \"pending\",\n      \"gId\": \"G3-002\",\n      \"reason\": \"new_unwired\"\n    }",
        ),
    )
    .expect("add G3-002 reg");
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\nG3-002\tnewUnwired\tnew_unwired\n",
    )
    .expect("add G3-002 pending");

    let grow_report = check_repo(&tmp.path, Some("HEAD"));
    assert!(!grow_report.ok);
    assert!(
        grow_report
            .errors
            .iter()
            .any(|e| e.contains("shrink-only violation against `HEAD`: new pending ID `G3-002`")),
        "{:?}",
        grow_report.errors
    );
}

const RECORD_FN: &str = r#"fn record() {
    let line = format!("{} {} {}\n", env!("CARGO_CRATE_NAME"), module_path!(), std::process::id());
    std::io::Write::write_all(
        &mut std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(concat!(env!("CARGO_MANIFEST_DIR"), "/runs.txt"))
            .expect("open runs"),
        line.as_bytes(),
    )
    .expect("record run");
}
"#;

fn write_merged_fixture(
    root: &Path,
    merged: &[&str],
    files: &[(&str, &str)],
    cases: &[(&str, &str)],
) {
    write_cargo_fixture_repo(root);
    let crate_dir = root.join("server-rs/crates/sample-crate");
    fs::create_dir_all(crate_dir.join("tests/suite")).expect("mkdir suite");
    fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"sample-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n",
    )
    .expect("write merged Cargo.toml");
    let suite: String = merged
        .iter()
        .map(|name| format!("#[path = \"../{name}.rs\"]\nmod {name};\n"))
        .collect();
    fs::write(crate_dir.join("tests/suite/all.rs"), suite).expect("write suite");
    for (name, body) in files {
        fs::write(
            crate_dir.join(format!("tests/{name}.rs")),
            format!("{RECORD_FN}\n{body}"),
        )
        .expect("write test file");
    }
    let keys: String = (0..cases.len())
        .map(|i| format!("\"k{i}\": true,"))
        .collect();
    fs::write(
        root.join(DEFAULT_SETTINGS_SOURCE_PATH),
        format!("pub fn default_settings_json() {{ json!({{ {keys} }}) }}\n"),
    )
    .expect("write merged settings");
    let entries: Vec<serde_json::Value> = cases
        .iter()
        .enumerate()
        .map(|(i, (target, test_id))| {
            serde_json::json!({
                "key": format!("k{i}"),
                "status": "verified",
                "consumerPath": "server-rs/crates/sample-crate/src/lib.rs",
                "consumerSymbol": "apply_alpha",
                "behaviorRunner": "cargo",
                "behaviorPackage": "sample-crate",
                "behaviorTargetKind": "test",
                "behaviorTargetName": target,
                "behaviorTestPath": format!("server-rs/crates/sample-crate/tests/{target}.rs"),
                "behaviorTestId": test_id
            })
        })
        .collect();
    let registry = serde_json::json!({
        "schemaSource": DEFAULT_SETTINGS_SOURCE_PATH,
        "schemaFunction": "default_settings_json",
        "entries": entries
    });
    fs::write(root.join(REGISTRY_PATH), registry.to_string()).expect("write merged registry");
    fs::write(root.join(PENDING_PATH), "").expect("write merged pending");
}

fn recorded_runs(root: &Path) -> Vec<(String, String, String)> {
    let mut runs: Vec<(String, String, String)> =
        fs::read_to_string(root.join("server-rs/crates/sample-crate/runs.txt"))
            .expect("read runs")
            .lines()
            .map(|line| {
                let mut words = line.split(' ').map(str::to_string);
                let mut word = || words.next().expect("run record word");
                (word(), word(), word())
            })
            .collect();
    runs.sort_by(|a, b| a.1.cmp(&b.1));
    runs
}

#[test]
fn merged_targets_run_in_the_merged_binary_one_process_per_original_target() {
    let tmp = TempDir::new("merged-routing");
    let body = "#[test]\nfn same() { record(); }\n";
    write_merged_fixture(
        &tmp.path,
        &["baz", "foo_bar"],
        &[
            ("foo", body),
            ("foo_bar", body),
            ("baz", body),
            ("baz_qux", body),
        ],
        &[
            ("foo", "same"),
            ("foo_bar", "same"),
            ("baz", "same"),
            ("baz_qux", "same"),
        ],
    );

    let report = check_repo(&tmp.path, None);
    assert!(report.ok, "errors: {:?}", report.errors);
    assert_eq!(report.executed_rust_tests, 4);
    let runs = recorded_runs(&tmp.path);
    let binaries: Vec<(&str, &str)> = runs
        .iter()
        .map(|(binary, module, _)| (binary.as_str(), module.as_str()))
        .collect();
    assert_eq!(
        binaries,
        [
            ("all", "all::baz"),
            ("all", "all::foo_bar"),
            ("baz_qux", "baz_qux"),
            ("foo", "foo"),
        ]
    );
    let processes: std::collections::BTreeSet<&str> =
        runs.iter().map(|(_, _, pid)| pid.as_str()).collect();
    assert_eq!(processes.len(), 4, "{runs:?}");
}

#[test]
fn merged_targets_report_failed_ignored_and_absent_tests_under_their_original_ids() {
    let tmp = TempDir::new("merged-verdicts");
    let passing_and_skipped =
        "#[test]\nfn kept() { record(); }\n\n#[test]\n#[ignore]\nfn skipped() {}\n";
    let cases = [("foo", "kept"), ("foo", "skipped"), ("foo", "absent")];
    let files = [("foo", passing_and_skipped)];

    write_merged_fixture(&tmp.path, &[], &files, &cases);
    let standalone = check_repo(&tmp.path, None);
    write_merged_fixture(&tmp.path, &["foo"], &files, &cases);
    let merged = check_repo(&tmp.path, None);
    assert_eq!(merged.errors, standalone.errors);
    assert_eq!(
        merged.errors,
        [
            "key `k1` test `skipped` failed: missing `test skipped ... ok`",
            "key `k2` test `absent` failed: missing `test absent ... ok`",
        ]
    );
    let binaries: std::collections::BTreeSet<String> = recorded_runs(&tmp.path)
        .into_iter()
        .map(|(binary, _, _)| binary)
        .collect();
    assert_eq!(binaries.into_iter().collect::<Vec<_>>(), ["all", "foo"]);

    write_merged_fixture(
        &tmp.path,
        &["foo"],
        &[(
            "foo",
            "mod inner {\n    #[test]\n    fn broken() { panic!(\"nested boom\"); }\n}\n",
        )],
        &[("foo", "inner::broken")],
    );
    let failed = check_repo(&tmp.path, None);
    let [error] = failed.errors.as_slice() else {
        panic!("expected one failure, got {:?}", failed.errors);
    };
    assert!(
        error.starts_with("key `k0` test `inner::broken` failed: cargo exited"),
        "{error}"
    );
    assert!(error.contains("thread 'inner::broken'"), "{error}");
    assert!(error.contains("nested boom"), "{error}");
    assert!(!error.contains("foo::inner"), "{error}");
}

#[test]
fn unreadable_merged_test_list_fails_every_case_without_running_any() {
    let tmp = TempDir::new("merged-unreadable");
    let body = "#[test]\nfn same() { record(); }\n";
    write_merged_fixture(&tmp.path, &[], &[("foo", body)], &[("foo", "same")]);
    fs::write(
        tmp.path
            .join("server-rs/crates/sample-crate/tests/suite/all.rs"),
        "#[path = \"../foo.rs\"]\npub mod foo;\n",
    )
    .expect("write unreadable suite");

    let report = check_repo(&tmp.path, None);
    assert_eq!(
        report.errors,
        [
            "key `k0` test `same` failed: unrecognized merged test list `server-rs/crates/sample-crate/tests/suite/all.rs` at line 2"
        ]
    );
    assert!(
        !tmp.path
            .join("server-rs/crates/sample-crate/runs.txt")
            .exists()
    );
}

#[test]
fn behavior_runs_do_not_rebuild_what_a_plain_shell_already_built() {
    let tmp = TempDir::new("shell-env");
    write_cargo_fixture_repo(&tmp.path);
    let crate_dir = tmp.path.join("server-rs/crates/sample-crate");
    fs::write(
        crate_dir.join("build.rs"),
        r#"fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_MANIFEST_DIR");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_NAME");
    std::io::Write::write_all(
        &mut std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("builds.txt")
            .expect("open builds"),
        b"build\n",
    )
    .expect("record build");
}
"#,
    )
    .expect("write build.rs");
    for target in [&["--lib"][..], &["--test", "sample_e2e"][..]] {
        let mut shell = Command::new("cargo");
        shell
            .args(["test", "--locked", "--no-run", "-p", "sample-crate"])
            .arg("--manifest-path")
            .arg(tmp.path.join("server-rs/Cargo.toml"))
            .args(target);
        for (name, _) in std::env::vars_os() {
            if name
                .to_str()
                .is_some_and(|n| n.starts_with("CARGO_MANIFEST_") || n.starts_with("CARGO_PKG_"))
            {
                shell.env_remove(name);
            }
        }
        assert!(shell.status().expect("run cargo").success());
    }
    let builds = || fs::read_to_string(crate_dir.join("builds.txt")).expect("read builds");
    assert_eq!(builds().lines().count(), 1);

    let report = check_repo(&tmp.path, None);
    assert!(report.ok, "errors: {:?}", report.errors);
    assert_eq!(builds().lines().count(), 1, "the gate rebuilt the fixture");
}
