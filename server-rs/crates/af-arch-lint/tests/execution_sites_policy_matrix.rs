#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::{AdapterInvocation, CheckAdapterViolation, run_check_adapter};

const RULE: &str = "execution-sites-require-policy";
const SCRIPT: &str = ".agent-flow/checks/execution-sites-require-policy.sh";
const FIXTURES: &str = ".agent-flow/checks/fixtures/execution-sites-require-policy";
const SRC_REL: &str = "server-rs/crates/af-desk-server/src/case.rs";

static SEQ: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest_dir.join("../../..")).expect("canonical repo root")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-exec-sites-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_rule(root: &Path, target: &Path) -> Vec<CheckAdapterViolation> {
    let cmd = vec![SCRIPT.to_string()];
    run_check_adapter(&AdapterInvocation {
        repo_root: root,
        target_dir: target,
        rule_id: RULE,
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run execution-sites adapter")
    .violations
}

fn case_keys(violations: &[CheckAdapterViolation]) -> BTreeSet<(String, String)> {
    violations
        .iter()
        .map(|v| {
            let parts: Vec<&str> = v.fingerprint.split(':').collect();
            assert!(parts.len() >= 5, "unexpected fingerprint {}", v.fingerprint);
            let n = parts.len();
            assert_eq!(
                parts[n - 4],
                "fn",
                "unexpected fingerprint {}",
                v.fingerprint
            );
            (parts[n - 3].to_string(), parts[n - 2].to_string())
        })
        .collect()
}

fn run_case(label: &str, body: &str) -> Vec<CheckAdapterViolation> {
    let root = repo_root();
    let tree = temp_tree(label);
    let full = tree.join(SRC_REL);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir src");
    fs::write(&full, body).expect("write case");
    let out = run_rule(&root, &tree);
    let _ = fs::remove_dir_all(&tree);
    out
}

#[test]
fn negative_fixture_pins_every_bypass_case() {
    let root = repo_root();
    let violations = run_rule(&root, &root.join(FIXTURES).join("negative"));
    let expected: BTreeSet<(String, String)> = [
        ("bypass_missing_gate", "missing"),
        ("bypass_gate_after_launch", "order"),
        ("bypass_discarded_gate", "discard"),
        ("bypass_discarded_named_underscore_gate", "discard"),
        ("bypass_discarded_ok_gate", "discard"),
        ("bypass_discarded_run_db_gate", "discard"),
        ("bypass_unrechecked_retry", "reinvoke"),
        ("bypass_create_automation_run", "missing"),
        ("bypass_create_bot_run", "missing"),
        ("bypass_execute_managed_one_shot", "missing"),
        ("bypass_run_one_shot", "missing"),
        ("bypass_provider_command_new", "missing"),
        ("bypass_discarded_typed_underscore_gate", "discard"),
        ("bypass_discarded_std_mem_drop_gate", "discard"),
        ("bypass_swallowed_unwrap_or_default_gate", "discard"),
    ]
    .into_iter()
    .map(|(f, k)| (f.to_string(), k.to_string()))
    .collect();
    assert_eq!(violations.len(), expected.len(), "{violations:?}");
    assert_eq!(case_keys(&violations), expected);
}

#[test]
fn positive_fixture_has_no_violations() {
    let root = repo_root();
    let violations = run_rule(&root, &root.join(FIXTURES).join("positive"));
    assert!(violations.is_empty(), "{violations:?}");
}

#[test]
fn each_discarded_or_swallowed_gate_form_is_individually_detected() {
    let cases = [
        (
            "typed-underscore",
            "let _: Result<(), StopReason> = crate::policy_shadow::enforce_stop_policy(db, m, false, false);",
        ),
        (
            "typed-named-underscore",
            "let _unused: Result<(), StopReason> = enforce_provider_policy(params);",
        ),
        (
            "std-mem-drop",
            "std::mem::drop(crate::policy_shadow::enforce_stop_policy(db, m, false, false));",
        ),
        ("core-mem-drop", "core::mem::drop(effective_policy(input));"),
        ("mem-drop", "mem::drop(enforce_af_start_policy(params));"),
        (
            "unwrap-or-default-binding",
            "let allowed = crate::policy_shadow::enforce_stop_policy(db, m, false, false).unwrap_or_default();",
        ),
        (
            "unwrap-or-default-stmt",
            "enforce_stop_policy(db, m, false, false).unwrap_or_default();",
        ),
        (
            "typed-underscore-run-db",
            "let _: Result<(), String> = run_db(db, |d| { Ok(enforce_stop_policy(d, m, false, false)) }).await;",
        ),
    ];
    for (label, gate_line) in cases {
        let body = format!(
            "pub async fn site() {{\n    {gate_line}\n    let _ = run_turn(&cli, &transport, handles, |_| {{}}).await;\n}}\n"
        );
        let violations = run_case(label, &body);
        assert_eq!(violations.len(), 1, "{label}: {violations:?}");
        let keys = case_keys(&violations);
        assert!(
            keys.contains(&("site".to_string(), "discard".to_string())),
            "{label}: {violations:?}"
        );
    }
}

#[test]
fn typed_or_checked_gate_bindings_are_not_flagged() {
    let cases = [
        (
            "typed-binding-checked",
            "let gate: Result<(), StopReason> = enforce_stop_policy(db, m, false, false);\n    if gate.is_err() {\n        return;\n    }",
        ),
        (
            "question-mark",
            "let enforced: Enforced = enforce_provider_policy(params)?;",
        ),
        (
            "drop-method-elsewhere",
            "if enforce_stop_policy(db, m, false, false).is_err() {\n        return;\n    }\n    guard.drop_ref();",
        ),
    ];
    for (label, gate_line) in cases {
        let body = format!(
            "pub async fn site() {{\n    {gate_line}\n    let _ = run_turn(&cli, &transport, handles, |_| {{}}).await;\n}}\n"
        );
        let violations = run_case(label, &body);
        assert!(violations.is_empty(), "{label}: {violations:?}");
    }
}
