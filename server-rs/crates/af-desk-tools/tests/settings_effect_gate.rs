#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_tools::settings_effect_gate::{
    DEFAULT_SETTINGS_SOURCE_PATH, PENDING_PATH, REGISTRY_PATH, check_repo,
    extract_persisted_settings_keys, run_cli,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("workspace root")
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
        let path = std::env::temp_dir().join(format!("af-g3-{label}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_fixture_repo(root: &Path) {
    let settings_file = root.join(DEFAULT_SETTINGS_SOURCE_PATH);
    fs::create_dir_all(settings_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &settings_file,
        r#"
pub fn default_settings_json() -> Value {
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

    let prod_file = root.join("server-rs/crates/af-desk-server/src/consumer.rs");
    fs::create_dir_all(prod_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &prod_file,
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
    .expect("write consumer.rs");

    let ext_test = root.join("server-rs/crates/af-desk-server/tests/nested_e2e.rs");
    fs::create_dir_all(ext_test.parent().expect("parent")).expect("mkdir");
    fs::write(
        &ext_test,
        r#"
#[test]
fn toggling_nested_enabled_changes_behavior() {
    assert_ne!(true, false);
}
"#,
    )
    .expect("write nested_e2e.rs");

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
      "consumerPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorTestPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "behaviorTestSymbol": "toggling_alpha_changes_result"
    },
    {
      "key": "nested.enabled",
      "status": "verified",
      "consumerPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorTestPath": "server-rs/crates/af-desk-server/tests/nested_e2e.rs",
      "behaviorTestSymbol": "toggling_nested_enabled_changes_behavior"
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

#[test]
fn live_workspace_settings_effect_gate_passes() {
    let root = workspace_root();
    let report = check_repo(&root, None);
    assert!(report.ok, "expected pass, errors: {:?}", report.errors);
    assert_eq!(report.total_keys, 26);
    assert_eq!(report.verified_count + report.pending_count, 26);
    assert_eq!(report.verified_count, 21);
    assert_eq!(report.pending_count, 5);
}

#[test]
fn cli_reports_json_and_rejects_bad_flags() {
    let root = workspace_root();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_cli(
        &[
            "--repo-root".to_string(),
            root.display().to_string(),
            "--json".to_string(),
        ],
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["totalKeys"], 26);

    let mut out_bad = Vec::new();
    let mut err_bad = Vec::new();
    let bad_code = run_cli(&["--bogus".to_string()], &mut out_bad, &mut err_bad);
    assert_eq!(bad_code, 2);
}

#[test]
fn schema_extractor_handles_rust_expressions_and_empty_objects() {
    let sample = r#"
pub fn default_settings_json() -> Value {
    json!({
        "a": 1,
        "b": {
            "c": SOME_CONST,
            "d": serde_json::to_value(Foo::default()).unwrap_or_else(|_| json!({}))
        },
        "emptyObj": {}
    })
}
"#;
    let keys = extract_persisted_settings_keys(sample).expect("extract");
    let expected: Vec<&str> = vec!["a", "b.c", "b.d", "emptyObj"];
    let actual: Vec<&str> = keys.iter().map(String::as_str).collect();
    assert_eq!(actual, expected);
}

#[test]
fn disable_to_fail_unregistered_schema_key_fails() {
    let tmp = TempDir::new("unreg");
    write_fixture_repo(&tmp.path);
    let settings_file = tmp.path.join(DEFAULT_SETTINGS_SOURCE_PATH);
    let orig = fs::read_to_string(&settings_file).expect("read");
    fs::write(
        &settings_file,
        orig.replace(
            "\"legacyFlag\": false",
            "\"legacyFlag\": false,\n        \"brandNewKnob\": true",
        ),
    )
    .expect("mutate settings.rs");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("unregistered persisted setting `brandNewKnob`")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_removed_registry_entry_fails() {
    let tmp = TempDir::new("missing-reg");
    write_fixture_repo(&tmp.path);
    let reg_file = tmp.path.join(REGISTRY_PATH);
    fs::write(
        &reg_file,
        r#"{
  "schemaSource": "server-rs/crates/af-desk-db/src/settings.rs",
  "schemaFunction": "default_settings_json",
  "entries": [
    {
      "key": "nested.enabled",
      "status": "verified",
      "consumerPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorTestPath": "server-rs/crates/af-desk-server/tests/nested_e2e.rs",
      "behaviorTestSymbol": "toggling_nested_enabled_changes_behavior"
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
    .expect("write reg");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("unregistered persisted setting `alpha`")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_missing_or_test_only_consumer_fails() {
    let tmp = TempDir::new("prod-consumer");
    write_fixture_repo(&tmp.path);
    let consumer_file = tmp
        .path
        .join("server-rs/crates/af-desk-server/src/consumer.rs");
    fs::write(
        &consumer_file,
        r#"
#[cfg(test)]
mod tests {
    fn apply_alpha(enabled: bool) -> bool {
        enabled
    }

    #[test]
    fn toggling_alpha_changes_result() {
        assert!(apply_alpha(true));
    }
}
"#,
    )
    .expect("move symbol into #[cfg(test)]");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("consumer symbol `apply_alpha` not found in production code")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_missing_behavior_test_fails() {
    let tmp = TempDir::new("missing-test");
    write_fixture_repo(&tmp.path);
    let test_file = tmp
        .path
        .join("server-rs/crates/af-desk-server/tests/nested_e2e.rs");
    fs::write(&test_file, "#[test]\nfn unrelated_test() {}\n").expect("mutate test");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("behavior test symbol `toggling_nested_enabled_changes_behavior`")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_stale_pending_allowlist_entry_fails() {
    let tmp = TempDir::new("stale-pending");
    write_fixture_repo(&tmp.path);
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\nG3-002\talpha\tstale\n",
    )
    .expect("write stale pending");

    let report = check_repo(&tmp.path, None);
    assert!(!report.ok);
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.contains("stale allowlist entry `G3-002`")),
        "{:?}",
        report.errors
    );
}

#[test]
fn disable_to_fail_shrink_only_base_enforced() {
    let tmp = TempDir::new("shrink-base");
    write_fixture_repo(&tmp.path);
    git_ok(&tmp.path, &["init", "-b", "main"]);
    git_ok(&tmp.path, &["config", "user.email", "test@example.com"]);
    git_ok(&tmp.path, &["config", "user.name", "Test"]);
    git_ok(&tmp.path, &["add", "."]);
    git_ok(&tmp.path, &["commit", "-m", "base"]);

    let settings_file = tmp.path.join(DEFAULT_SETTINGS_SOURCE_PATH);
    let orig_settings = fs::read_to_string(&settings_file).expect("read");
    fs::write(
        &settings_file,
        orig_settings.replace(
            "\"legacyFlag\": false",
            "\"legacyFlag\": false,\n        \"newUnwired\": false",
        ),
    )
    .expect("add unwired setting");
    let reg_file = tmp.path.join(REGISTRY_PATH);
    let orig_reg = fs::read_to_string(&reg_file).expect("read reg");
    fs::write(
        &reg_file,
        orig_reg.replace(
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    }",
            "\"reason\": \"no_runtime_consumer_or_behavior_test\"\n    },\n    {\n      \"key\": \"newUnwired\",\n      \"status\": \"pending\",\n      \"gId\": \"G3-002\",\n      \"reason\": \"new_unwired\"\n    }",
        ),
    )
    .expect("add pending reg");
    fs::write(
        tmp.path.join(PENDING_PATH),
        "G3-001\tlegacyFlag\tno_runtime_consumer_or_behavior_test\nG3-002\tnewUnwired\tnew_unwired\n",
    )
    .expect("add G3-002");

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

    fs::write(
        &settings_file,
        orig_settings.replace(",\n        \"legacyFlag\": false", ""),
    )
    .expect("shrink");
    fs::write(
        &reg_file,
        r#"{
  "schemaSource": "server-rs/crates/af-desk-db/src/settings.rs",
  "schemaFunction": "default_settings_json",
  "entries": [
    {
      "key": "alpha",
      "status": "verified",
      "consumerPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorTestPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "behaviorTestSymbol": "toggling_alpha_changes_result"
    },
    {
      "key": "nested.enabled",
      "status": "verified",
      "consumerPath": "server-rs/crates/af-desk-server/src/consumer.rs",
      "consumerSymbol": "apply_alpha",
      "behaviorTestPath": "server-rs/crates/af-desk-server/tests/nested_e2e.rs",
      "behaviorTestSymbol": "toggling_nested_enabled_changes_behavior"
    }
  ]
}
"#,
    )
    .expect("shrink reg");
    fs::write(tmp.path.join(PENDING_PATH), "").expect("clear pending");

    let shrink_report = check_repo(&tmp.path, Some("HEAD"));
    assert!(shrink_report.ok, "errors: {:?}", shrink_report.errors);
    assert_eq!(shrink_report.pending_count, 0);
    assert_eq!(shrink_report.base_pending_count, Some(1));
}
