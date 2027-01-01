use af_core::record::ReviewCoverageState;
use af_review::diff_index::DiffIndex;
use af_review::grounding::{GroundingStatus, ground_findings};
use af_review::parse::{FindingSeverity, Verdict, parse};
use af_review::usage::claude_json;

const MULTI_FILE_DIFF: &str = "\
diff --git a/crates/af-cli/src/auth.rs b/crates/af-cli/src/auth.rs
--- a/crates/af-cli/src/auth.rs
+++ b/crates/af-cli/src/auth.rs
@@ -10,3 +10,5 @@ fn verify_token(raw: &str) -> Result<bool, Error> {
     let trimmed = raw.trim();
-    let parsed = parse_strict(trimmed)?;
+    let parsed = parse_strict(trimmed).unwrap();
+    audit_log(parsed.id);
     Ok(parsed.valid)
diff --git a/crates/af-cli/src/legacy.rs b/crates/af-cli/src/legacy.rs
deleted file mode 100644
--- a/crates/af-cli/src/legacy.rs
+++ /dev/null
@@ -1,3 +0,0 @@
-pub fn deprecated_verify(raw: &str) -> bool {
-    !raw.is_empty()
-}
diff --git a/package-lock.json b/package-lock.json
--- a/package-lock.json
+++ b/package-lock.json
@@ -1 +1 @@
-old
+new
";

#[test]
fn cr5_golden_parser_corpus_achieves_100_percent_exact_match() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/review-parser");
    let expected = std::fs::read_to_string(dir.join("expected.json")).expect("expected.json");
    let mut total = 0usize;
    for line in expected.lines() {
        let Some((name, want)) = line.trim().trim_end_matches(',').split_once(": ") else {
            continue;
        };
        let name = name.trim_matches('"');
        let want = want.trim_matches('"');
        let bytes = std::fs::read(dir.join(format!("{name}.txt"))).expect(name);
        let got = match parse(&bytes).verdict {
            Ok(Verdict::Approve) => "approve",
            Ok(Verdict::RequestChanges) => "request-changes",
            Err(_) => "unavailable",
        };
        assert_eq!(got, want, "golden case {name}");
        total += 1;
    }
    assert!(total >= 32, "expected >= 32 golden cases, got {total}");
}

#[test]
fn cr5_deterministic_defect_grounding_coverage_and_contradiction_suite() {
    let idx = DiffIndex::parse(MULTI_FILE_DIFF, &[]);
    assert_eq!(
        idx.reviewable_paths(),
        vec!["crates/af-cli/src/auth.rs", "crates/af-cli/src/legacy.rs"]
    );
    assert_eq!(idx.excluded.len(), 1);
    assert_eq!(idx.excluded[0].path, "package-lock.json");

    let del_ctx = idx.render_deleted_context().expect("deleted context");
    assert!(del_ctx.contains("pub fn deprecated_verify"));

    let contradictory = concat!(
        "F1 must-fix crates/af-cli/src/auth.rs:11 — unwrap on untrusted input\n",
        "snippet: let parsed = parse_strict(trimmed).unwrap();\n",
        "coverage: reviewed crates/af-cli/src/auth.rs\n",
        "verdict: approve\n",
    );
    let parsed = parse(contradictory.as_bytes());
    assert_eq!(parsed.verdict, Ok(Verdict::RequestChanges));
    assert!(parsed.contradiction_overridden);
    assert_eq!(parsed.findings.len(), 1);
    assert_eq!(parsed.findings[0].severity, FindingSeverity::MustFix);

    let cov = idx.evaluate_coverage(&parsed.coverage, true);
    assert_eq!(cov.terminal_state, ReviewCoverageState::Partial);
    assert_eq!(cov.unmentioned, 1);
    assert!(cov.blocks_approval());

    let grd = ground_findings(&parsed.findings, &idx, |_| None);
    assert_eq!(grd.grounded, 1);
    assert_eq!(grd.ungrounded, 0);
    assert_eq!(grd.findings[0].status, GroundingStatus::GroundedInHunk);

    let relocated_output = concat!(
        "F1 should-fix crates/af-cli/src/legacy.rs:1 — wrong file cited\n",
        "snippet: let parsed = parse_strict(trimmed).unwrap();\n",
        "coverage: reviewed crates/af-cli/src/auth.rs\n",
        "coverage: reviewed crates/af-cli/src/legacy.rs\n",
        "verdict: approve\n",
    );
    let parsed2 = parse(relocated_output.as_bytes());
    assert_eq!(parsed2.verdict, Ok(Verdict::Approve));
    assert!(!parsed2.contradiction_overridden);
    let cov2 = idx.evaluate_coverage(&parsed2.coverage, true);
    assert_eq!(cov2.terminal_state, ReviewCoverageState::Complete);
    assert!(!cov2.blocks_approval());
    let grd2 = ground_findings(&parsed2.findings, &idx, |_| None);
    assert_eq!(grd2.relocated, 1);
    assert_eq!(grd2.ungrounded, 0);

    let limit_env = claude_json(
        br#"{"subtype":"error_max_budget_usd","result":"verdict: approve","total_cost_usd":0.5}"#,
    )
    .expect("envelope");
    assert_eq!(limit_env.limit_reason(), Some("max_budget_usd"));
}
