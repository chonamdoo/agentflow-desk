#![forbid(unsafe_code)]

use std::path::Path;

use af_adr_lint::rules::check_unrun_tests_repo;

#[test]
fn every_test_target_in_the_repo_is_run_by_ci_or_listed() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut violations = Vec::new();
    check_unrun_tests_repo(&repo_root, &mut violations);
    let rendered: Vec<String> = violations.iter().map(ToString::to_string).collect();
    assert!(rendered.is_empty(), "{}", rendered.join("\n"));
}
