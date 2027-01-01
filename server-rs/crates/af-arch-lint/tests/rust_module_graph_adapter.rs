#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_adr_lint::diff::parse_unified_diff;
use af_arch_lint::adapter::{AdapterInvocation, GraphPayload, run_graph_adapter};
use af_arch_lint::fixtures::verify_all_rule_fixtures;
use af_arch_lint::graph::evaluate_graph_rule;
use af_arch_lint::schema::ArchRulesConfig;
use af_arch_lint::toml_io::parse_rules_toml;
use af_arch_lint::universal::evaluate_universal_rule_on_diff;

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn workspace_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest_dir.join("../../..")).expect("canonical repo root")
}

fn load_repo_config(repo_root: &Path) -> ArchRulesConfig {
    let raw = fs::read_to_string(repo_root.join(".agent-flow/arch-rules.toml"))
        .expect("read arch-rules.toml");
    parse_rules_toml(&raw).expect("parse arch-rules.toml")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-rust-graph-{label}-{}-{n}-{nanos}",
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

fn run_rust_graph_adapter(repo_root: &Path, target_dir: &Path) -> GraphPayload {
    let cmd = vec![".agent-flow/checks/rust-module-graph.sh".to_string()];
    run_graph_adapter(&AdapterInvocation {
        repo_root,
        target_dir,
        rule_id: "rust-module-graph-test",
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run rust-module-graph.sh adapter")
}

#[test]
fn adapter_extracts_real_edges_and_ignores_comments_strings_and_cfg_test() {
    let repo_root = workspace_repo_root();
    let dir = temp_tree("lex-precision");

    write_file(
        &dir,
        "server-rs/crates/af-alpha/Cargo.toml",
        concat!(
            "[package]\n",
            "name = \"af-alpha\"\n",
            "version = \"0.1.0\"\n",
            "[dependencies]\n",
            "af-beta = { path = \"../af-beta\" }\n",
            "[dev-dependencies]\n",
            "af-gamma = { path = \"../af-gamma\" }\n",
        ),
    );
    write_file(
        &dir,
        "server-rs/crates/af-alpha/src/lib.rs",
        concat!(
            "mod other;\n",
            "mod sub;\n",
            "pub struct Holder {\n",
            "    #[cfg(test)]\n",
            "    test_only: Option<u32>,\n",
            "}\n",
            "use crate::sub::{\n",
            "    a,\n",
            "    b::deep,\n",
            "};\n",
            "pub fn prod_entry() {\n",
            "    let _comment_like = \"use af_gamma::in_string;\\n{\";\n",
            "    let _raw = r#\"use af_gamma::in_raw; { unbalanced\"#;\n",
            "    let _ch = '{';\n",
            "    crate::other::run();\n",
            "    a();\n",
            "    deep();\n",
            "}\n",
            "pub mod inner {\n",
            "    pub fn call_parent() {\n",
            "        super::prod_entry();\n",
            "    }\n",
            "}\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    use af_gamma::in_cfg_test;\n",
            "    const RAW_BRACE: &str = r#\"{\"#;\n",
            "    fn t() { in_cfg_test(); let _ = RAW_BRACE; }\n",
            "}\n",
        ),
    );
    write_file(
        &dir,
        "server-rs/crates/af-alpha/src/sub/mod.rs",
        "pub mod b;\npub fn a() {}\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-alpha/src/sub/b.rs",
        "use super::a;\npub fn deep() { a(); }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-alpha/src/other.rs",
        "use af_beta::helper;\npub fn run() { helper(); }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-beta/src/lib.rs",
        "pub fn helper() {}\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-gamma/src/lib.rs",
        "pub fn in_cfg_test() {}\n",
    );

    let payload = run_rust_graph_adapter(&repo_root, &dir);
    assert_eq!(payload.schema_version, "af-arch-graph/1");

    let edge_pairs: BTreeSet<(String, String)> = payload
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();

    assert!(edge_pairs.contains(&("af_alpha".to_string(), "af_beta".to_string())));
    assert!(edge_pairs.contains(&("af_alpha".to_string(), "af_alpha::sub".to_string())));
    assert!(edge_pairs.contains(&("af_alpha".to_string(), "af_alpha::sub::b".to_string())));
    assert!(edge_pairs.contains(&("af_alpha".to_string(), "af_alpha::other".to_string())));
    assert!(edge_pairs.contains(&("af_alpha::sub::b".to_string(), "af_alpha::sub".to_string())));
    assert!(edge_pairs.contains(&("af_alpha::other".to_string(), "af_beta".to_string())));

    assert!(
        !edge_pairs
            .iter()
            .any(|(_, to)| to == "af_gamma" || to.starts_with("af_gamma::")),
        "comments, strings, dev-dependencies, and #[cfg(test)] must never emit af_gamma edges: {edge_pairs:?}"
    );
    assert!(
        !edge_pairs.iter().any(|(from, to)| from == to),
        "adapter must not emit self-edges: {edge_pairs:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn policy_fixture_blocks_each_host_module() {
    let root = workspace_repo_root();
    let config = load_repo_config(&root);
    let rule = config
        .rules
        .iter()
        .find(|rule| rule.id == "af-policy-pure-core")
        .expect("policy rule");
    let graph = run_rust_graph_adapter(&root, &root.join(&rule.fixtures.negative));
    let fingerprints: BTreeSet<_> = evaluate_graph_rule(rule, &graph)
        .into_iter()
        .map(|violation| violation.fingerprint)
        .collect();
    for module in ["env", "fs", "io", "net", "process", "thread", "time"] {
        assert!(
            fingerprints.contains(&format!("layer_deny:af_policy->std::{module}")),
            "{module}: {fingerprints:?}"
        );
    }
}

#[test]
fn paired_fixtures_verify_and_disable_to_fail_catches_weakened_rules() {
    let repo_root = workspace_repo_root();
    let config = load_repo_config(&repo_root);

    let rule_ids: BTreeSet<&str> = config.rules.iter().map(|r| r.id.as_str()).collect();
    for expected in [
        "secret-prefix-ssot",
        "af-redact-leaf-isolation",
        "af-desk-db-no-server-dep",
        "af-adr-lint-zero-workspace-deps",
        "routes-batch1-no-later-batches",
        "routes-batch2-no-later-batches",
        "qa-not-import-af-invoker",
        "desk-gpui-ui-components-pure",
        "no-rust-dead-code-allow",
        "no-rust-clippy-allow",
    ] {
        assert!(
            rule_ids.contains(expected),
            "expected rule '{expected}' in .agent-flow/arch-rules.toml"
        );
    }

    let report = verify_all_rule_fixtures(&repo_root, &config);
    assert!(
        report.is_ok(),
        "all paired fixtures must verify cleanly: {:?}",
        report.failures
    );
    assert_eq!(report.verified_rules, config.rules.len());

    let mut weakened_graph = config.clone();
    let redact_rule = weakened_graph
        .rules
        .iter_mut()
        .find(|r| r.id == "af-redact-leaf-isolation")
        .expect("af-redact-leaf-isolation rule");
    redact_rule.deny_targets = vec!["nonexistent_crate".to_string()];
    let weakened_graph_report = verify_all_rule_fixtures(&repo_root, &weakened_graph);
    assert!(
        !weakened_graph_report.is_ok(),
        "weakening deny_targets must fail paired negative fixture verification"
    );
    assert!(
        weakened_graph_report
            .failures
            .iter()
            .any(|f| f.rule_id == "af-redact-leaf-isolation")
    );

    let mut weakened_ratchet = config;
    let dead_code_rule = weakened_ratchet
        .rules
        .iter_mut()
        .find(|r| r.id == "no-rust-dead-code-allow")
        .expect("no-rust-dead-code-allow rule");
    dead_code_rule.tokens = vec!["__never_present_token__".to_string()];
    let weakened_ratchet_report = verify_all_rule_fixtures(&repo_root, &weakened_ratchet);
    assert!(
        !weakened_ratchet_report.is_ok(),
        "weakening diff_token_ratchet tokens must fail paired negative fixture verification"
    );
    assert!(
        weakened_ratchet_report
            .failures
            .iter()
            .any(|f| f.rule_id == "no-rust-dead-code-allow")
    );
}

#[test]
fn transitive_boundary_violation_and_diff_token_ratchet_catch_regressions() {
    let repo_root = workspace_repo_root();
    let config = load_repo_config(&repo_root);

    let dir = temp_tree("transitive-violation");
    write_file(
        &dir,
        "server-rs/crates/af-redact/src/lib.rs",
        "use af_helper::bridge;\npub fn f() { bridge(); }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-helper/src/lib.rs",
        "use af_desk_server::config::Config;\npub fn bridge() { let _ = std::any::type_name::<Config>(); }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/config.rs",
        "pub struct Config;\n",
    );

    let payload = run_rust_graph_adapter(&repo_root, &dir);
    let redact_rule = config
        .rules
        .iter()
        .find(|r| r.id == "af-redact-leaf-isolation")
        .expect("af-redact-leaf-isolation rule");
    let violations = evaluate_graph_rule(redact_rule, &payload);
    assert!(
        !violations.is_empty(),
        "transitive af_redact -> af_helper -> af_desk_server path must be caught"
    );
    assert!(violations[0].message.contains("af_helper"));
    let _ = fs::remove_dir_all(&dir);

    let dead_code_rule = config
        .rules
        .iter()
        .find(|r| r.id == "no-rust-dead-code-allow")
        .expect("no-rust-dead-code-allow rule");
    let clippy_rule = config
        .rules
        .iter()
        .find(|r| r.id == "no-rust-clippy-allow")
        .expect("no-rust-clippy-allow rule");

    let diff_text = concat!(
        "diff --git a/server-rs/crates/af-desk-db/src/new_mod.rs b/server-rs/crates/af-desk-db/src/new_mod.rs\n",
        "new file mode 100644\n",
        "--- /dev/null\n",
        "+++ b/server-rs/crates/af-desk-db/src/new_mod.rs\n",
        "@@ -0,0 +1,6 @@\n",
        "+const STRING_ONLY: &str = \"#[allow(dead_code)] #[allow(clippy::all)]\";\n",
        "+#[allow(dead_code)]\n",
        "+fn unused_fn() {}\n",
        "+#[allow(clippy::too_many_arguments)]\n",
        "+pub fn many_args() {}\n",
        "+pub fn ok() { let _ = STRING_ONLY; }\n",
    );
    let file_body = concat!(
        "const STRING_ONLY: &str = \"#[allow(dead_code)] #[allow(clippy::all)]\";\n",
        "#[allow(dead_code)]\n",
        "fn unused_fn() {}\n",
        "#[allow(clippy::too_many_arguments)]\n",
        "pub fn many_args() {}\n",
        "pub fn ok() { let _ = STRING_ONLY; }\n",
    );
    let diffs = parse_unified_diff(diff_text);

    let dead_hits = evaluate_universal_rule_on_diff(
        dead_code_rule,
        &config.repo.exclude_globs,
        &diffs,
        &|_| Some(file_body.to_string()),
    );
    assert_eq!(
        dead_hits.len(),
        1,
        "expected only real attribute on line 2: {dead_hits:?}"
    );
    assert_eq!(dead_hits[0].line, 2);

    let clippy_hits =
        evaluate_universal_rule_on_diff(clippy_rule, &config.repo.exclude_globs, &diffs, &|_| {
            Some(file_body.to_string())
        });
    assert_eq!(
        clippy_hits.len(),
        1,
        "expected only real attribute on line 4: {clippy_hits:?}"
    );
    assert_eq!(clippy_hits[0].line, 4);
}

#[test]
fn use_regex_does_not_match_cause_or_pause_and_resolves_relative_child_mods_and_aliases() {
    let repo_root = workspace_repo_root();
    let dir = temp_tree("use-boundary-and-relative-mods");

    write_file(
        &dir,
        "server-rs/crates/af-desk-server/Cargo.toml",
        concat!(
            "[package]\n",
            "name = \"af-desk-server\"\n",
            "version = \"0.1.0\"\n",
            "[dependencies.af-redact]\n",
            "path = \"../af-redact\"\n",
        ),
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/routes_batch2/mod.rs",
        concat!(
            "pub mod af_cli;\n",
            "pub mod projects;\n",
            "pub use af_cli::handle_af;\n",
            "use crate::routes_batch1 as b1;\n",
            "pub fn dispatch(cause: bool, pause: bool) {\n",
            "    let _ = cause && crate::routes_batch1::run_db();\n",
            "    if pause { projects::list(); }\n",
            "    af_cli::invoke_af();\n",
            "    b1::run_db();\n",
            "}\n",
            "#[cfg(all(unix, not(any(windows, test, miri))))]\n",
            "pub mod prod_unix {\n",
            "    use af_redact::redact;\n",
            "    pub fn run() { redact(); }\n",
            "}\n",
            "#[cfg(all(test, not(windows)))]\n",
            "mod unix_tests {\n",
            "    use af_gamma::never_included;\n",
            "    fn t() { never_included(); }\n",
            "}\n",
        ),
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/routes_batch2/af_cli.rs",
        "pub fn handle_af() {}\npub fn invoke_af() {}\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/routes_batch2/projects.rs",
        "pub fn list() {}\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/routes_batch1/mod.rs",
        "pub fn run_db() -> bool { true }\n",
    );
    write_file(
        &dir,
        "server-rs/crates/af-redact/src/lib.rs",
        "pub fn redact() {}\n",
    );

    let payload = run_rust_graph_adapter(&repo_root, &dir);
    let node_set: BTreeSet<&str> = payload.nodes.iter().map(String::as_str).collect();
    let edge_pairs: BTreeSet<(String, String)> = payload
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();

    assert!(
        !node_set.contains("af_cli"),
        "relative child module 'af_cli' must not create bogus top-level crate node: {node_set:?}"
    );
    assert!(edge_pairs.contains(&(
        "af_desk_server::routes_batch2".to_string(),
        "af_desk_server::routes_batch2::af_cli".to_string(),
    )));
    assert!(edge_pairs.contains(&(
        "af_desk_server::routes_batch2".to_string(),
        "af_desk_server::routes_batch2::projects".to_string(),
    )));
    assert!(edge_pairs.contains(&(
        "af_desk_server::routes_batch2".to_string(),
        "af_desk_server::routes_batch1".to_string(),
    )));
    assert!(edge_pairs.contains(&(
        "af_desk_server::routes_batch2".to_string(),
        "af_redact".to_string(),
    )));
    assert!(edge_pairs.contains(&("af_desk_server".to_string(), "af_redact".to_string(),)));
    assert!(
        !edge_pairs
            .iter()
            .any(|(_, to)| to == "af_gamma" || to.starts_with("af_gamma::")),
        "#[cfg(all(test, not(windows)))] must not emit af_gamma edges: {edge_pairs:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn control_desk_modal_ids_follow_production_calls_only() {
    fn copy_fixture(from: &Path, to: &Path) {
        fs::create_dir_all(to).expect("fixture directory");
        for entry in fs::read_dir(from).expect("fixture files") {
            let entry = entry.expect("fixture");
            let target = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy_fixture(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).expect("copy fixture");
            }
        }
    }

    let checks = workspace_repo_root().join(".agent-flow/checks");
    let root = temp_tree("modal-ids");
    copy_fixture(&checks.join("fixtures/control-desk-sync/positive"), &root);
    let map = root.join("docs/qa/desk-feature-map.md");
    let sample = root.join("experiments/desk-gpui/crates/desk-gpui/src/modal.rs");
    let src = sample.parent().expect("source directory");
    fs::write(
        src.join("main.rs"),
        r#"mod pane; mod modal; mod panel; mod shared; #[path="shared.rs"] mod alias;
        mod moved; mod outside; mod chain; mod top; mod outer;
        #[cfg_attr(unix, path="actual.rs")] mod uncertain;
        #[cfg(test)] mod debug;
        #[cfg(test)] #[path="outside/corner.rs"] mod probe;
        #[path="panel/.."] mod nested { mod inside; }
        #[cfg_attr(not(test), path = "./actual.rs")] mod sample;
        #[cfg(test)] #[path = "preview/src/lib.rs"] mod preview;"#,
    )
    .expect("crate");
    fs::write(
        src.join("debug.rs"),
        r#"fn demo() { render_modal_close_button("debug-close", "x", palette); }"#,
    )
    .expect("test module");
    fs::write(
        src.join("panel.rs"),
        r#"#[cfg(test)] #[path = "panel/parts/close.rs"] mod preview;
        #[cfg_attr(not(test), path = "parts")] mod pairing { mod close; }
        mod implicit { mod close; }
        fn show() { mod local { #[path="close.rs"] mod close; } }"#,
    )
    .expect("inline modules");
    fs::create_dir_all(src.join("preview/src")).expect("nested sources");
    fs::write(src.join("shared.rs"), "mod child;").expect("shared module");
    fs::write(
        src.join("moved.rs"),
        r#"#![path="parts/source.rs"] mod extra;"#,
    )
    .expect("inner path");
    fs::write(src.join("top.rs"), r#"#![path="."] pub mod corner;"#).expect("root parent");
    fs::create_dir_all(src.join("outer")).expect("reuse directory");
    fs::write(src.join("outer.rs"), "mod again;").expect("reused module");
    fs::write(
        src.join("outer/again.rs"),
        r#"#[path="../outer.rs"] mod reused;"#,
    )
    .expect("reuse path");
    fs::write(src.join("inside.rs"), r#"#![path="."] mod corner;"#).expect("parent path");
    fs::write(src.join("outside.rs"), r#"#![path="../src/panel/leaf.rs"] pub mod corner; fn show() { render_modal_close_button("outside-direct-close", "x", palette); }"#).expect("outside path");
    fs::write(
        src.join("chain.rs"),
        r#"#![path="a/b/../foo.rs"] pub mod sub;"#,
    )
    .expect("chained path");
    fs::create_dir_all(src.join("a/b")).expect("chained directory");
    fs::write(src.join("a/sub.rs"), "pub mod bridge;").expect("implicit module");
    fs::create_dir_all(src.join("a/sub")).expect("implicit directory");
    fs::write(
        src.join("a/sub/bridge.rs"),
        r#"#![path="."] pub mod corner;"#,
    )
    .expect("nested parent");
    for dir in [
        "outside",
        "parts",
        "panel/parts",
        "panel/implicit",
        "local",
        "panel/local",
        "shared",
        "moved",
    ] {
        fs::create_dir_all(src.join(dir)).expect("module directory");
    }
    for (name, id) in [
        ("again.rs", "reused-close"),
        ("uncertain.rs", "uncertain-shadow-close"),
        ("outside/corner.rs", "outside-shadow-close"),
        ("a/b/corner.rs", "chain-close"),
        ("child.rs", "alias-child-close"),
        ("shared/child.rs", "shared-child-close"),
        ("local/close.rs", "local-close"),
        ("panel/local/close.rs", "local-shadow-close"),
        ("parts/extra.rs", "inner-path-close"),
        ("moved/extra.rs", "inner-shadow-close"),
        ("panel/corner.rs", "parent-close"),
        ("corner.rs", "parent-shadow-close"),
        ("parts/close.rs", "explicit-close"),
        ("panel/parts/close.rs", "shadow-close"),
        ("panel/implicit/close.rs", "implicit-close"),
        ("sample.rs", "unused-close"),
        ("actual.rs", "active-close"),
        ("preview/src/lib.rs", "preview-close"),
    ] {
        fs::write(src.join(name), format!(r#"fn demo() {{ crate::r#ui_components::render_modal_close_button("{id}", "x", palette); }}"#)).expect("module choice");
    }
    let check = |source: &str| {
        fs::write(&sample, source).expect("write Rust example");
        let out = std::process::Command::new("sh")
            .arg(checks.join("control-desk-sync.sh"))
            .arg(&root)
            .env("AF_ARCH_LINT_BIN", env!("CARGO_BIN_EXE_af-arch-lint"))
            .output()
            .expect("control desk check");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let payload = af_arch_lint::adapter::parse_check_payload(
            &String::from_utf8(out.stdout).expect("output"),
        )
        .expect("report");
        payload
            .violations
            .into_iter()
            .map(|entry| entry.message)
            .collect::<Vec<_>>()
    };
    let absent = [
        "close-label",
        "close-second-id",
        "test-close-id",
        "other-close",
        "test-fn-close",
        "raw-close",
        "array-close",
        "all-close",
        "any-close",
        "tokio-close",
        "gpui-close",
        "text-close",
        "inner-close",
        "method-close",
        "generic-probe-close",
        "disabled-field-close",
        "disabled-arg-close",
        "nested-arm-close",
        "other-attribute-close",
        "debug-close",
        "unused-close",
        "preview-close",
        "shadow-close",
        "local-shadow-close",
        "inner-shadow-close",
        "parent-shadow-close",
        "outside-shadow-close",
        "uncertain-shadow-close",
        "false-close",
        "bool-close",
        "test-arg-close",
        "other-type-close",
    ];
    let ids = [
        absent.as_slice(),
        &[
            "wrapper-close-id",
            "production-close",
            "field-close",
            "arg-close",
            "arm-close",
            "after-callback-close",
            "vec-close",
            "repeat-close",
            "active-arg-close",
            "active-close",
            "explicit-close",
            "implicit-close",
            "raw-vec-close",
            "alias-child-close",
            "shared-child-close",
            "local-close",
            "inner-path-close",
            "parent-close",
            "chain-close",
            "reused-close",
            "outside-direct-close",
        ],
    ]
    .concat();
    let source = r##"
#[cfg(test)]
fn example() { render_modal_close_button("test-fn-close", "x", palette, cb); }
const EXAMPLE: &str = r#"render_modal_close_button("raw-close", "x", palette, cb)"#;
#[cfg(test)]
fn with_array(value: [u8; 4]) { render_modal_close_button("array-close", "x", palette, cb); }
#[cfg(all(test, target_os = "macos"))]
fn only_test() { render_modal_close_button("all-close", "x", palette, cb); }
#[cfg(any(test, feature = "test-support"))]
fn helpers() { render_modal_close_button("any-close", "x", palette, cb); }
#[tokio::test]
async fn worker() { render_modal_close_button("tokio-close", "x", palette, cb); }
#[gpui::test]
fn ui() { render_modal_close_button("gpui-close", "x", palette, cb); }
mod hidden {
    #![cfg(test)]
    fn demo() { render_modal_close_button("inner-close", "x", palette, cb); }
}
#[cfg(test)]
mod tests {
    fn t() { render_modal_close_button("test-close-id", "x", palette, cb); }
}
#[cfg(not(test))]
fn prod(#[cfg(test)] debug: bool) {
    #[cfg(false)] render_modal_close_button("false-close", "x", palette);
    #[cfg(all(test, true))] render_modal_close_button("bool-close", "x", palette);
    Other::render_modal_close_button("other-type-close", "x", palette);
    render_modal_close_button(#[cfg(test)] "test-arg-close", #[cfg(not(test))] "active-arg-close", "x", palette);
    crate::ui_components::render_modal_close_button("wrapper-close-id", "close-label", palette);
    render_modal_close_button(dynamic, "close-second-id", palette);
    other_render_modal_close_button("other-close", "x", palette);
    #[cfg(test)]
    let _probe: Result<_, ()> = Ok(render_modal_close_button("generic-probe-close", "x", palette, cb));
    let _ = Controls {
        #[cfg(feature = "test-support")] callback: None::<fn()>,
        #[cfg(test)] probe: render_modal_close_button("disabled-field-close", "x", palette, cb),
        close: render_modal_close_button("after-callback-close", "x", palette, cb),
    };
    let _ = vec![render_modal_close_button("vec-close", "x", palette, cb)];
    let _ = r#vec![render_modal_close_button("raw-vec-close", "x", palette, cb)];
    let _ = vec![render_modal_close_button("repeat-close", "x", palette); 2];
    div().child(#[cfg(test)] render_modal_close_button("disabled-arg-close", "x", palette, cb));
    match enabled {
        #[cfg(not(not(test)))] _ => render_modal_close_button("nested-arm-close", "x", palette, cb),
        _ => (),
    }
    #[cfg_attr(not(test), cfg(test))]
    let _ = render_modal_close_button("other-attribute-close", "x", palette, cb);
    other.render_modal_close_button("method-close", "x", palette, cb);
    let _ = stringify!(render_modal_close_button("text-close", "x", palette, cb));
    render_modal_close_button("production-close", "x", palette, cb);
    let _ = Controls { #[cfg(test)] debug: true, close: render_modal_close_button("field-close", "x", palette, cb) };
    div().child(#[cfg(test)] div()).child(render_modal_close_button("arg-close", "x", palette, cb));
    match enabled {
        #[cfg(test)] true => (),
        _ => { render_modal_close_button("arm-close", "x", palette, cb); }
    }
}
"##;
    let mut contents = fs::read_to_string(&map).expect("map");
    for id in &ids {
        contents.push_str(&format!("\n- `gpui-id:{id}`"));
    }
    fs::write(map, contents).expect("write map");
    let missing = |id: &str| format!("cited selector gpui-id:{id} not found in repository sources");
    let mut expected = absent.map(missing).to_vec();
    assert_eq!(check(source), expected);
    expected.push(missing("wrapper-close-id"));
    assert_eq!(
        check(&source.replace("wrapper-close-id", "wrapper-close-renamed")),
        expected
    );
    let removed = source
        .lines()
        .filter(|line| !line.contains("wrapper-close-id"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(check(&removed), expected);
    fs::remove_dir_all(root).expect("clean fixture");
}
