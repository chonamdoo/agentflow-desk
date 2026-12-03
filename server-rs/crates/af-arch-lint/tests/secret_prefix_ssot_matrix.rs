#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::{AdapterInvocation, run_check_adapter};
use af_arch_lint::check::{CheckOptions, run_check};
use af_arch_lint::toml_io::parse_rules_toml;

static MATRIX_SEQ: AtomicU64 = AtomicU64::new(1);

fn workspace_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest_dir.join("../../..")).expect("canonical repo root")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = MATRIX_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-secret-ssot-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(&full, body).expect("write file");
}

fn run_ssot_adapter(
    repo_root: &Path,
    target_dir: &Path,
) -> Vec<af_arch_lint::adapter::CheckAdapterViolation> {
    let cmd = vec![".agent-flow/checks/secret-prefix-ssot.sh".to_string()];
    let payload = run_check_adapter(&AdapterInvocation {
        repo_root,
        target_dir,
        rule_id: "secret-prefix-ssot",
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run secret-prefix-ssot adapter");
    payload.violations
}

#[test]
fn c12_every_secret_prefix_and_table_symbol_is_individually_detected() {
    let repo_root = workspace_repo_root();
    let prefixes = [
        "sk-",
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "sk_live_",
        "sk_test_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxe-",
        "xoxe.xoxb-",
        "xoxe.xoxp-",
        "xoxe.xoxa-",
        "xoxe.xoxr-",
        "xoxe.xoxe-",
        "AKIA",
        "ASIA",
        "akia",
        "asia",
        "AIza",
        "aiza",
        "npm_",
        "pypi-",
        "-----BEGIN",
        "-----BEGIN ",
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----",
    ];

    for (idx, prefix) in prefixes.iter().enumerate() {
        let dir = temp_tree(&format!("prefix-{idx}"));
        write_file(
            &dir,
            "server-rs/crates/af-desk-db/src/sample.rs",
            &format!("pub const PREFIX: &str = \"{prefix}\";\n"),
        );
        let violations = run_ssot_adapter(&repo_root, &dir);
        assert_eq!(
            violations.len(),
            1,
            "prefix '{prefix}' must produce exactly 1 violation (got {violations:?})"
        );
        assert_eq!(violations[0].rule_id, "secret-prefix-ssot");
        assert_eq!(
            violations[0].path,
            "server-rs/crates/af-desk-db/src/sample.rs"
        );
        assert_eq!(violations[0].line, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    let symbols = [
        "const SECRET_TOKEN_PREFIXES: &[&str] = &[];\n",
        "const SECRET_KEY_NAMES: &[&str] = &[];\n",
        "fn is_mcp_sensitive_key(_k: &str) -> bool { false }\n",
    ];
    for (idx, snippet) in symbols.iter().enumerate() {
        let dir = temp_tree(&format!("symbol-{idx}"));
        write_file(&dir, "server-rs/crates/af-desk-db/src/sample.rs", snippet);
        let violations = run_ssot_adapter(&repo_root, &dir);
        assert_eq!(
            violations.len(),
            1,
            "symbol snippet '{snippet}' must produce exactly 1 violation (got {violations:?})"
        );
        assert_eq!(violations[0].rule_id, "secret-prefix-ssot");
        assert_eq!(violations[0].line, 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn cfg_test_parser_never_hides_production_code_or_drifts_on_raw_and_multiline_strings() {
    let repo_root = workspace_repo_root();
    let dir = temp_tree("cfg-test-precision");

    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/field_attr.rs",
        concat!(
            "pub struct Holder {\n",
            "    #[cfg(test)]\n",
            "    test_only_field: Option<u32>,\n",
            "}\n",
            "impl Default for Holder {\n",
            "    fn default() -> Self {\n",
            "        let _ = \"sk-\";\n",
            "        Self { #[cfg(test)] test_only_field: None }\n",
            "    }\n",
            "}\n",
            "pub fn prod_after_field_init() -> bool {\n",
            "    let tag = \"ghp_\";\n",
            "    !tag.is_empty()\n",
            "}\n",
        ),
    );

    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/raw_and_multiline.rs",
        concat!(
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    const RAW_OPEN_BRACE: &str = r#\"{\n",
            "        unbalanced brace inside raw string\n",
            "    \"#;\n",
            "    const MULTILINE_BRACE: &str = \"{\n",
            "        unbalanced brace inside multiline string\n",
            "    \";\n",
            "    const CHAR_BRACE: char = '{';\n",
            "    const UNICODE_CHAR: char = '\\u{1234}';\n",
            "    const ALLOWED_IN_TEST: &str = \"sk-\";\n",
            "}\n",
            "pub fn prod_after_test_mod(s: &str) -> bool {\n",
            "    s.starts_with(\"AKIA\")\n",
            "}\n",
        ),
    );

    write_file(
        &dir,
        "server-rs/crates/af-redact/src/allowed.rs",
        "pub const CANONICAL: &str = \"sk-\";\n",
    );

    write_file(
        &dir,
        "server-rs/crates/af-desk-db/tests/allowed_test.rs",
        "const TEST_LITERAL: &str = \"ghp_\";\n",
    );

    let violations = run_ssot_adapter(&repo_root, &dir);
    let pairs: Vec<(&str, usize)> = violations
        .iter()
        .map(|v| (v.path.as_str(), v.line))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("server-rs/crates/af-desk-server/src/field_attr.rs", 7),
            ("server-rs/crates/af-desk-server/src/field_attr.rs", 12),
            (
                "server-rs/crates/af-desk-server/src/raw_and_multiline.rs",
                14
            ),
        ],
        "production lines after #[cfg(test)] fields and raw/multiline test mods must be scanned without drift"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn real_repo_passes_secret_prefix_ssot_rule_with_verified_fixtures() {
    let repo_root = workspace_repo_root();
    let config_path = repo_root.join(".agent-flow/arch-rules.toml");
    let raw_toml = fs::read_to_string(&config_path).expect("read arch-rules.toml");
    let config = parse_rules_toml(&raw_toml).expect("parse arch-rules.toml");
    let expected_verified = config
        .rules
        .iter()
        .filter(|r| r.enabled && (r.kind.requires_adapter() || !r.fixtures.is_empty()))
        .count();
    let report = run_check(&CheckOptions {
        repo_root,
        config_path,
        diff_source: None,
        allow_policy_update: false,
    })
    .expect("af-arch-lint check runs on repo");
    assert_eq!(report.exit_code, 0, "violations: {:?}", report.violations);
    assert_eq!(report.blocking_count, 0);
    assert_eq!(
        report.fixture_verification.verified_rules, expected_verified,
        "expected all {expected_verified} configured rule fixtures verified"
    );
}
