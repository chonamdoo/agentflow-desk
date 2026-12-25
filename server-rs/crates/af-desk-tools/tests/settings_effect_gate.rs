#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::settings_effect_gate::{
    DEFAULT_SETTINGS_SOURCE_PATH, PENDING_PATH, REGISTRY_PATH, check_repo,
    extract_persisted_settings_keys, run_cli,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
