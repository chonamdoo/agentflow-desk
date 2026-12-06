#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use af_adr_lint::comments::check_comments_and_doc_attrs;
use af_adr_lint::diff::parse_unified_diff;
use af_adr_lint::lexer::{Language, lex_source};
use af_adr_lint::{CommentViolationKind, lint_comments_in_diff_with_files};

fn build_added_file_diff(path: &str, content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    for line in lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[test]
fn reports_new_comments_with_exact_file_line_and_kind_across_all_five_languages() {
    let rust_src = concat!(
        "pub fn ok() {\n",
        "    // rust explain\n",
        "    /// doc in body\n",
        "    let _ = 1;\n",
        "}\n",
        "/// private fn doc\n",
        "fn helper() {}\n",
        "mod hidden {\n",
        "    //! inner in private mod\n",
        "}\n",
        "/// orphan doc\n",
    );
    let ts_src = concat!(
        "export function run() {\n",
        "  // ts explain\n",
        "  // eslint-disable-next-line no-console\n",
        "  // @ts-ignore\n",
        "  return 1;\n",
        "}\n",
        "class Boxed {\n",
        "  /** private method doc */\n",
        "  private secret() {}\n",
        "}\n",
    );
    let kt_src = concat!(
        "class Service {\n",
        "    // kotlin explain\n",
        "    /** private kt doc */\n",
        "    private fun helper(): Int = 1\n",
        "}\n",
    );
    let swift_src = concat!(
        "public struct App {\n",
        "    // swift explain\n",
        "    // swiftlint:disable force_cast\n",
        "    /// private swift doc\n",
        "    private func helper() -> Int { 1 }\n",
        "}\n",
    );
    let py_src = concat!(
        "def compute(x: int) -> int:\n",
        "    # python explain\n",
        "    y = x + 1  # noqa: E501\n",
        "    z = y  # type: ignore[assignment]\n",
        "    w = z  # pyright: ignore\n",
        "    v = w  # pyre-ignore\n",
        "    return v\n",
    );

    let mut diff = String::new();
    let mut files = BTreeMap::new();
    for (path, src) in [
        ("src/lib.rs", rust_src),
        ("src/app.ts", ts_src),
        ("src/Main.kt", kt_src),
        ("Sources/App.swift", swift_src),
        ("app/worker.py", py_src),
    ] {
        diff.push_str(&build_added_file_diff(path, src));
        files.insert(path.to_string(), src.to_string());
    }

    let outcome = lint_comments_in_diff_with_files(&diff, &files);
    assert!(
        !outcome.used_hunk_fallback,
        "matching full files should not use hunk fallback"
    );

    let summary: Vec<(&str, usize, CommentViolationKind, &str)> = outcome
        .findings
        .iter()
        .map(|f| (f.path.as_str(), f.line, f.kind, f.rule))
        .collect();

    assert!(summary.contains(&(
        "src/lib.rs",
        2,
        CommentViolationKind::ExplanatoryComment,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/lib.rs",
        3,
        CommentViolationKind::DocInBody,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/lib.rs",
        6,
        CommentViolationKind::NonPublicDoc,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/lib.rs",
        9,
        CommentViolationKind::InnerDocInPrivateMod,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/lib.rs",
        11,
        CommentViolationKind::DanglingDoc,
        "ADR-0001-NO-COMMENTS"
    )));

    assert!(summary.contains(&(
        "src/app.ts",
        2,
        CommentViolationKind::ExplanatoryComment,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/app.ts",
        3,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "src/app.ts",
        4,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "src/app.ts",
        8,
        CommentViolationKind::NonPublicDoc,
        "ADR-0001-NO-COMMENTS"
    )));

    assert!(summary.contains(&(
        "src/Main.kt",
        2,
        CommentViolationKind::ExplanatoryComment,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "src/Main.kt",
        3,
        CommentViolationKind::NonPublicDoc,
        "ADR-0001-NO-COMMENTS"
    )));

    assert!(summary.contains(&(
        "Sources/App.swift",
        2,
        CommentViolationKind::ExplanatoryComment,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "Sources/App.swift",
        3,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "Sources/App.swift",
        4,
        CommentViolationKind::NonPublicDoc,
        "ADR-0001-NO-COMMENTS"
    )));

    assert!(summary.contains(&(
        "app/worker.py",
        2,
        CommentViolationKind::ExplanatoryComment,
        "ADR-0001-NO-COMMENTS"
    )));
    assert!(summary.contains(&(
        "app/worker.py",
        3,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "app/worker.py",
        4,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "app/worker.py",
        5,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
    assert!(summary.contains(&(
        "app/worker.py",
        6,
        CommentViolationKind::LintSuppression,
        "ADR-0001-LINT-SUPPRESSION"
    )));
}

#[test]
fn ignores_pre_existing_comments_outside_added_lines_diff_only() {
    let rust_full = concat!(
        "// pre-existing rust comment\n",
        "pub fn run() -> i32 {\n",
        "    let x = 2;\n",
        "    x\n",
        "}\n",
    );
    let py_full = concat!(
        "# pre-existing python comment\n",
        "def run():\n",
        "    return 2\n",
    );
    let diff = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -1,5 +1,5 @@\n",
        " // pre-existing rust comment\n",
        " pub fn run() -> i32 {\n",
        "-    let x = 1;\n",
        "+    let x = 2;\n",
        "     x\n",
        " }\n",
        "diff --git a/app/run.py b/app/run.py\n",
        "--- a/app/run.py\n",
        "+++ b/app/run.py\n",
        "@@ -1,3 +1,3 @@\n",
        " # pre-existing python comment\n",
        " def run():\n",
        "-    return 1\n",
        "+    return 2\n",
    );
    let mut files = BTreeMap::new();
    files.insert("src/lib.rs".to_string(), rust_full.to_string());
    files.insert("app/run.py".to_string(), py_full.to_string());

    let outcome = lint_comments_in_diff_with_files(diff, &files);
    assert!(!outcome.used_hunk_fallback);
    assert!(
        outcome.findings.is_empty(),
        "pre-existing comments must not be reported: {:?}",
        outcome.findings
    );
}

#[test]
fn allows_ci_exceptions_and_matches_ci_code_path() {
    let rust_src = concat!(
        "// SPDX-License-Identifier: MIT\n",
        "// OS(macos): kqueue coalesces events (FB123456)\n",
        "// See ADR-0001\n",
        "// rustfmt::skip\n",
        "/// Public API entry.\n",
        "pub fn api() -> i32 {\n",
        "    1\n",
        "}\n",
    );
    let ts_src = concat!(
        "// SPDX-License-Identifier: Apache-2.0\n",
        "/// <reference types=\"node\" />\n",
        "// prettier-ignore\n",
        "/** Public TS API. */\n",
        "export function run(): number {\n",
        "  return 1;\n",
        "}\n",
    );
    let kt_src = concat!(
        "// SPDX-License-Identifier: MIT\n",
        "/** Public Kotlin API. */\n",
        "class Service {\n",
        "    fun value(): Int = 1\n",
        "}\n",
    );
    let swift_src = concat!(
        "// swift-tools-version:6.0\n",
        "/// Public Swift API.\n",
        "public func start() -> Int { 1 }\n",
    );
    let py_src = concat!(
        "# SPDX-License-Identifier: MIT\n",
        "def api() -> int:\n",
        "    \"\"\"Public Python docstring.\"\"\"\n",
        "    return 1\n",
    );
    let md_src = "# Markdown heading\n// not source code\n";

    let mut diff = String::new();
    let mut files = BTreeMap::new();
    for (path, src) in [
        ("src/lib.rs", rust_src),
        ("src/app.ts", ts_src),
        ("src/Main.kt", kt_src),
        ("Sources/App.swift", swift_src),
        ("app/api.py", py_src),
        ("README.md", md_src),
    ] {
        diff.push_str(&build_added_file_diff(path, src));
        files.insert(path.to_string(), src.to_string());
    }

    let outcome = lint_comments_in_diff_with_files(&diff, &files);
    assert!(!outcome.used_hunk_fallback);
    assert!(
        outcome.findings.is_empty(),
        "allowed exceptions must not be reported: {:?}",
        outcome.findings
    );

    let file_diffs = parse_unified_diff(&diff);
    for fd in &file_diffs {
        let Some(path) = fd.new_path.as_deref() else {
            continue;
        };
        let Some(lang) = Language::from_path(path) else {
            continue;
        };
        let lexed = lex_source(lang, files.get(path).expect("file"));
        let mut ci_violations = Vec::new();
        check_comments_and_doc_attrs(path, &lexed, &fd.added_line_numbers(), &mut ci_violations);
        assert!(ci_violations.is_empty());
    }
}

#[test]
fn falls_back_to_hunk_synthesis_when_file_missing_or_stale() {
    let diff = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -10,2 +10,3 @@\n",
        " pub fn f() {\n",
        "+    // newly added comment\n",
        " }\n",
    );

    let missing_outcome = lint_comments_in_diff_with_files(diff, &BTreeMap::new());
    assert!(missing_outcome.used_hunk_fallback);
    assert_eq!(missing_outcome.findings.len(), 1);
    assert_eq!(missing_outcome.findings[0].path, "src/lib.rs");
    assert_eq!(missing_outcome.findings[0].line, 11);
    assert_eq!(
        missing_outcome.findings[0].kind,
        CommentViolationKind::ExplanatoryComment
    );

    let mut stale_files = BTreeMap::new();
    stale_files.insert("src/lib.rs".to_string(), "fn different() {}\n".to_string());
    let stale_outcome = lint_comments_in_diff_with_files(diff, &stale_files);
    assert!(stale_outcome.used_hunk_fallback);
    assert_eq!(stale_outcome.findings.len(), 1);
}

#[test]
fn compact_hunk_synthesis_handles_huge_and_usize_max_lines_and_line1_exceptions() {
    use std::time::{Duration, Instant};

    let huge_diff = concat!(
        "diff --git a/src/huge.rs b/src/huge.rs\n",
        "--- a/src/huge.rs\n",
        "+++ b/src/huge.rs\n",
        "@@ -1,1 +50000000,1 @@\n",
        "+// huge line explanatory comment\n",
    );
    let parsed_huge = parse_unified_diff(huge_diff);
    let compact_huge = parsed_huge[0]
        .synthesize_compact_content()
        .expect("compact content for huge line");
    assert!(
        compact_huge.content.len() < 128,
        "compact synthesis must be O(hunk_lines), got {} bytes",
        compact_huge.content.len()
    );
    let started = Instant::now();
    let huge_outcome = lint_comments_in_diff_with_files(huge_diff, &BTreeMap::new());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "huge line hunk synthesis must execute rapidly without O(max_line) expansion"
    );
    assert!(huge_outcome.used_hunk_fallback);
    assert_eq!(huge_outcome.findings.len(), 1);
    assert_eq!(huge_outcome.findings[0].path, "src/huge.rs");
    assert_eq!(huge_outcome.findings[0].line, 50_000_000);
    assert_eq!(
        huge_outcome.findings[0].kind,
        CommentViolationKind::ExplanatoryComment
    );

    let max_line = usize::MAX;
    let max_diff = format!(
        "diff --git a/src/max.rs b/src/max.rs\n\
         --- a/src/max.rs\n\
         +++ b/src/max.rs\n\
         @@ -1,1 +{max_line},3 @@\n\
          pub fn near_max() {{\n\
         +    // usize max comment\n\
          }}\n"
    );
    let started_max = Instant::now();
    let max_outcome = lint_comments_in_diff_with_files(&max_diff, &BTreeMap::new());
    assert!(
        started_max.elapsed() < Duration::from_secs(2),
        "usize::MAX hunk synthesis must not OOM or panic"
    );
    assert!(max_outcome.used_hunk_fallback);
    assert_eq!(max_outcome.findings.len(), 1);
    assert_eq!(max_outcome.findings[0].path, "src/max.rs");
    assert_eq!(max_outcome.findings[0].line, usize::MAX);
    assert_eq!(
        max_outcome.findings[0].kind,
        CommentViolationKind::ExplanatoryComment
    );

    let swift_multi_hunk = concat!(
        "diff --git a/Package.swift b/Package.swift\n",
        "--- a/Package.swift\n",
        "+++ b/Package.swift\n",
        "@@ -0,0 +1,1 @@\n",
        "+// swift-tools-version:6.0\n",
        "@@ -49999999,1 +50000000,2 @@\n",
        "+// swift-tools-version:6.0\n",
        "+// non-first-line comment\n",
    );
    let swift_outcome = lint_comments_in_diff_with_files(swift_multi_hunk, &BTreeMap::new());
    assert!(swift_outcome.used_hunk_fallback);
    let swift_lines: Vec<usize> = swift_outcome.findings.iter().map(|f| f.line).collect();
    assert_eq!(
        swift_lines,
        vec![50_000_000, 50_000_001],
        "line 1 swift-tools-version must stay allowed while line >= 2 directives are flagged with exact lines: {:?}",
        swift_outcome.findings
    );

    let swift_line2_only = concat!(
        "diff --git a/Package.swift b/Package.swift\n",
        "--- a/Package.swift\n",
        "+++ b/Package.swift\n",
        "@@ -1,1 +2,1 @@\n",
        "+// swift-tools-version:6.0\n",
    );
    let swift_line2_outcome = lint_comments_in_diff_with_files(swift_line2_only, &BTreeMap::new());
    assert!(swift_line2_outcome.used_hunk_fallback);
    assert_eq!(swift_line2_outcome.findings.len(), 1);
    assert_eq!(swift_line2_outcome.findings[0].line, 2);
}
