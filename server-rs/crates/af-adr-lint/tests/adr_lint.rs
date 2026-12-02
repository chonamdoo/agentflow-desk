#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use af_adr_lint::{Violation, check_manifests_in_dir, lint_diff_text, lint_diff_text_with_files};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("af-adr-lint-{prefix}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, content).expect("write temp file");
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_added_file_diff(path: &str, body: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let count = lines.len();
    let mut diff = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    );
    for line in lines {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

fn make_deleted_file_diff(path: &str, body: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let count = lines.len();
    let mut diff = format!(
        "diff --git a/{path} b/{path}\ndeleted file mode 100644\n--- a/{path}\n+++ /dev/null\n@@ -1,{count} +0,0 @@\n"
    );
    for line in lines {
        diff.push('-');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

fn has_rule(violations: &[Violation], rule: &str) -> bool {
    violations.iter().any(|v| v.rule == rule)
}

fn run_git_cmd(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@example.com")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_cli(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"));
    cmd.args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("ADR_ALLOW_LEGACY_TS");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run af-adr-lint")
}

#[test]
fn lexer_ignores_comments_and_keywords_inside_strings_chars_and_regexes() {
    let rs_diff = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        r####"pub fn sample() -> (&'static str, char, &'static str) {
    let raw = r#"// not a comment /* nested */ unsafe { }"#;
    let quote = '"';
    let lifetime: &'static str = "/* also not a comment */";
    (raw, quote, lifetime)
}"####,
    );
    assert!(lint_diff_text(&rs_diff, false).is_empty());

    let ts_diff = make_added_file_diff(
        "app/apps/web/src/components/sample.tsx",
        r#"export function Sample({ ok }: { ok: boolean }) {
  const re = /\/\/not-a-comment/g;
  const tpl = `hello ${ok ? "world" : "none"} // inside template`;
  return <div>{re.source + tpl}</div>;
}"#,
    );
    assert!(lint_diff_text(&ts_diff, false).is_empty());

    let kt_diff = make_added_file_diff(
        "mobile/android/app/src/main/java/Sample.kt",
        r#"fun sample(name: String): String {
    val raw = """// not a comment /* /* nested */ */"""
    val interp = "hi ${name.ifEmpty { "ok" }} // still string"
    return raw + interp
}"#,
    );
    assert!(lint_diff_text(&kt_diff, false).is_empty());

    let swift_diff = make_added_file_diff(
        "mobile/ios/AgentFlowApp/Sample.swift",
        r##"public func sample(_ name: String) -> String {
    let raw = #"// not a comment /* nested */"#
    let interp = "hi \(name.isEmpty ? "ok" : name)"
    return raw + interp
}"##,
    );
    assert!(lint_diff_text(&swift_diff, false).is_empty());
}

#[test]
fn lexer_handles_nested_block_comments_in_rust_kotlin_and_swift() {
    let rs_diff = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        "/* outer /* inner */ still outer */\npub fn ok() {}",
    );
    let rs_violations = lint_diff_text(&rs_diff, false);
    assert!(has_rule(&rs_violations, "ADR-0001-NO-COMMENTS"));

    let kt_diff = make_added_file_diff(
        "mobile/android/app/src/main/java/Sample.kt",
        "/* outer /* inner */ still outer */\nfun ok() = 1",
    );
    let kt_violations = lint_diff_text(&kt_diff, false);
    assert!(has_rule(&kt_violations, "ADR-0001-NO-COMMENTS"));

    let swift_diff = make_added_file_diff(
        "mobile/ios/AgentFlowApp/Sample.swift",
        "/* outer /* inner */ still outer */\npublic func ok() {}",
    );
    let swift_violations = lint_diff_text(&swift_diff, false);
    assert!(has_rule(&swift_violations, "ADR-0001-NO-COMMENTS"));
}

#[test]
fn no_comments_inline_exemptions_and_rejections() {
    let allowed = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        r#"// SPDX-License-Identifier: MIT
// Copyright 2026 AgentFlow Contributors
// rustfmt::skip
// prettier-ignore
// https://example.com/spec/v1
// See ADR-0013
// Tracked in #184
// RFC 9110
// SPEC §5.2
// OS(macos): CoreText truncates narrow flex boxes (FB12345678)
// KERNEL(linux): advisory flock behavior per POSIX.1-2008
// PROTOCOL(http1): reject bare LF per RFC 9112
// VENDOR(apple): Metal layer redraw workaround rdar://12345678
// VENDOR(sqlite): WAL checkpoint rule https://sqlite.org/wal.html
// VENDOR(openssl): CVE-2026-12345 mitigation
pub fn clean() {}"#,
    );
    let allowed_v = lint_diff_text(&allowed, false);
    assert!(allowed_v.is_empty(), "unexpected violations: {allowed_v:?}");

    let rejected_cases = [
        "// Increment the counter by one",
        "// ADR-0001: explain why we wrote this helper",
        "// See #184 because this workaround is temporary",
        "// VENDOR(gpui): workaround for #1",
        "// OS(macos): weird sizing without citation",
        "// KERNEL(): POSIX",
    ];
    for case in rejected_cases {
        let diff = make_added_file_diff(
            "server-rs/crates/sample/src/lib.rs",
            &format!("{case}\npub fn x() {{}}"),
        );
        let violations = lint_diff_text(&diff, false);
        assert!(
            has_rule(&violations, "ADR-0001-NO-COMMENTS"),
            "expected rejection for comment: {case}"
        );
    }
}

#[test]
fn no_comments_doc_comments_in_bodies_always_rejected_before_exemptions() {
    let rs_body = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        r#"pub fn f() {
    /// ADR-1:
    let _x = 1;
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&rs_body, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let rs_doc_attr_body = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        r#"pub fn f() {
    #[doc = "See ADR-0001"]
    let _x = 1;
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&rs_doc_attr_body, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let ts_body = make_added_file_diff(
        "app/apps/web/src/lib/sample.ts",
        r#"export class Session {
  opened(id: string) {
    /** See ADR-0001 */
    return id;
  }
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&ts_body, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let kt_body = make_added_file_diff(
        "mobile/android/app/src/main/java/Sample.kt",
        r#"class Session {
    init {
        /** See ADR-0001 */
        val x = 1
    }
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&kt_body, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let kt_expr_run_body = make_added_file_diff(
        "mobile/android/app/src/main/java/Sample.kt",
        "fun compute() = run {\n    /** See ADR-0001 */\n    1\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&kt_expr_run_body, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let swift_getter_body = make_added_file_diff(
        "mobile/ios/AgentFlowApp/Sample.swift",
        r#"public struct Session {
    public var label: String {
        /// See ADR-0001
        return "ok"
    }
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&swift_getter_body, false),
        "ADR-0001-NO-COMMENTS"
    ));
}

#[test]
fn no_comments_option_b_visibility_across_all_four_languages() {
    let kt_composable_private = make_added_file_diff(
        "mobile/android/app/src/main/java/View.kt",
        "/** Secret composable */\n@Composable private fun SecretView() {}",
    );
    assert!(has_rule(
        &lint_diff_text(&kt_composable_private, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let kt_internal = make_added_file_diff(
        "mobile/android/app/src/main/java/View.kt",
        "/** Internal helper */\ninternal fun helper() = 1",
    );
    assert!(has_rule(
        &lint_diff_text(&kt_internal, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let kt_single_expr_then_class = make_added_file_diff(
        "mobile/android/app/src/main/java/Model.kt",
        r#"fun a() = 1

/** Public model B */
class B {
    /** Public method c */
    fun c() = 2
}"#,
    );
    let kt_v = lint_diff_text(&kt_single_expr_then_class, false);
    assert!(kt_v.is_empty(), "unexpected Kotlin violations: {kt_v:?}");

    let ts_exported_class_method = make_added_file_diff(
        "app/apps/web/src/lib/session.ts",
        r#"export class Session {
  /** Opens the session. */
  opened(id: string) {
    return id;
  }
}"#,
    );
    let ts_v = lint_diff_text(&ts_exported_class_method, false);
    assert!(ts_v.is_empty(), "unexpected TS violations: {ts_v:?}");

    let ts_private_method = make_added_file_diff(
        "app/apps/web/src/lib/session.ts",
        r#"export class Session {
  /** Hidden helper. */
  private helper() {
    return 1;
  }
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&ts_private_method, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let swift_allowed = make_added_file_diff(
        "mobile/ios/AgentFlowApp/Api.swift",
        r#"/// Public API type.
public struct Api {
    /// Public readable counter.
    public private(set) var count: Int = 0
}"#,
    );
    let swift_v = lint_diff_text(&swift_allowed, false);
    assert!(
        swift_v.is_empty(),
        "unexpected Swift violations: {swift_v:?}"
    );

    for vis in ["private", "fileprivate", "internal"] {
        let swift_bad = make_added_file_diff(
            "mobile/ios/AgentFlowApp/Api.swift",
            &format!("/// Hidden\n@MainActor {vis} func hidden() {{}}"),
        );
        assert!(
            has_rule(&lint_diff_text(&swift_bad, false), "ADR-0001-NO-COMMENTS"),
            "expected Swift {vis} doc rejection"
        );
    }

    let rs_allowed = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        r#"//! Crate docs.
/// Public enum.
pub enum State {
    /// Variant doc.
    Ready,
}
/// Public trait.
pub trait Runner {
    /// Trait item doc.
    fn run(&self);
}
impl Runner for State {
    /// Trait impl item doc.
    fn run(&self) {}
}
/// Exported macro.
#[macro_export]
macro_rules! ok { () => {}; }"#,
    );
    let rs_v = lint_diff_text(&rs_allowed, false);
    assert!(rs_v.is_empty(), "unexpected Rust doc violations: {rs_v:?}");

    for bad_rs in [
        "/// Private fn\n#[inline] fn helper() {}",
        "/// Crate fn\npub(crate) fn helper() {}",
        "#[doc = \"private\"]\nfn helper() {}",
        "pub struct S {\n    /// Private field\n    x: i32,\n}",
        "pub struct S;\nimpl S {\n    /// Private method\n    fn hidden(&self) {}\n}",
    ] {
        let diff = make_added_file_diff("server-rs/crates/sample/src/lib.rs", bad_rs);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-COMMENTS"),
            "expected Rust non-pub doc rejection for: {bad_rs}"
        );
    }
}

#[test]
fn lint_suppression_rules_across_rust_ts_kotlin_and_swift() {
    for rs_case in [
        "#[allow(dead_code)]\nfn x() {}",
        "#![expect(clippy::all)]\npub fn x() {}",
        "#[cfg_attr(test, allow(unused))]\nfn x() {}",
    ] {
        let diff = make_added_file_diff("server-rs/crates/sample/src/lib.rs", rs_case);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected suppression violation for: {rs_case}"
        );
    }

    for ts_case in [
        "// eslint-disable-next-line no-console\nexport const a = 1;",
        "/* biome-ignore lint/suspicious/noExplicitAny */\nexport const a = 1;",
        "// @ts-ignore\nexport const a = 1;",
        "// @ts-expect-error\nexport const a = 1;",
        "// @ts-nocheck\nexport const a = 1;",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/lib/a.ts", ts_case);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected TS suppression violation for: {ts_case}"
        );
    }

    for kt_case in [
        "@Suppress(\"UNUSED\")\nfun a() = 1",
        "@SuppressLint(\"NewApi\")\nfun a() = 1",
        "@SuppressWarnings(\"unchecked\")\nfun a() = 1",
        "@file:SuppressLint(\"MissingPermission\")\npackage app",
        "@kotlin.Suppress(\"ALL\")\nfun a() = 1",
        "@android.annotation.SuppressLint(\"SetTextI18n\")\nfun a() = 1",
        "@java.lang.SuppressWarnings(\"all\")\nfun a() = 1",
    ] {
        let diff = make_added_file_diff("mobile/android/app/src/main/java/A.kt", kt_case);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected Kotlin suppression violation for: {kt_case}"
        );
    }

    let swift_diff = make_added_file_diff(
        "mobile/ios/AgentFlowApp/A.swift",
        "// swiftlint:disable line_length\npublic let a = 1",
    );
    assert!(has_rule(
        &lint_diff_text(&swift_diff, false),
        "ADR-0001-LINT-SUPPRESSION"
    ));
}

#[test]
fn unsafe_rust_and_cargo_toml_weakening_and_misnested_keys() {
    for bad_rs in [
        "pub fn f() { let _ = unsafe { 1 }; }",
        "pub unsafe fn f() {}",
        "unsafe impl Send for Foo {}",
        "pub unsafe trait Bar {}",
        "#[allow(unsafe_code)]\npub fn f() {}",
    ] {
        let diff = make_added_file_diff("server-rs/crates/sample/src/lib.rs", bad_rs);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-UNSAFE"),
            "expected ADR-0001-UNSAFE for: {bad_rs}"
        );
    }

    let forbid_rs = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        "#![forbid(unsafe_code)]\npub fn is_unsafe_path() -> bool { false }",
    );
    assert!(lint_diff_text(&forbid_rs, false).is_empty());

    let bad_manifests = [
        "[lints.rust]\nunsafe_code = \"allow\"",
        "[lints.rust]\nunsafe_code = \"warn\"",
        "[lints.rust]\nunsafe_code = { level = \"allow\" }",
        "[lints.rust]\nunsafe_code = { priority = 1 }",
        "[workspace.lints.rust.unsafe_code]\nlevel = \"allow\"",
        "[lints]\nrust.unsafe_code = \"warn\"",
        "[workspace.lints]\nrust.unsafe_code = { level = \"allow\" }",
        "[lints.rust]\nrust.unsafe_code = \"forbid\"",
        "[workspace.lints.rust]\nrust.unsafe_code = \"forbid\"",
        "[lints]\nworkspace = false",
    ];
    for body in bad_manifests {
        let diff = make_added_file_diff("server-rs/crates/sample/Cargo.toml", body);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-UNSAFE"),
            "expected ADR-0001-UNSAFE for manifest:\n{body}"
        );
    }

    let good_manifests = [
        "[lints]\nworkspace = true",
        "[lints]\nrust.unsafe_code = \"forbid\"",
        "[lints.rust]\nunsafe_code = { level = \"forbid\", priority = -1 }",
        "[workspace.lints.rust.unsafe_code]\nlevel = \"forbid\"",
    ];
    for body in good_manifests {
        let diff = make_added_file_diff("server-rs/crates/sample/Cargo.toml", body);
        let v = lint_diff_text(&diff, false);
        assert!(
            v.is_empty(),
            "unexpected violation for valid manifest:\n{body}\n{v:?}"
        );
    }
}

#[test]
fn check_manifests_validates_all_workspaces_and_rejects_misnested_or_missing_forbid() {
    let ok_repo = TempDir::new("manifests-ok");
    ok_repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-provider-exec\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    ok_repo.write(
        "crates/af-provider-exec/Cargo.toml",
        "[package]\nname = \"af-provider-exec\"\n[lints]\nworkspace = true\n",
    );
    ok_repo.write(
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/foo\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    ok_repo.write(
        "server-rs/crates/foo/Cargo.toml",
        "[package]\nname = \"foo\"\n[lints]\nworkspace = true\n",
    );
    ok_repo.write(
        "experiments/desk-gpui/Cargo.toml",
        "[workspace]\nmembers = [\"crates/ui\"]\n",
    );
    ok_repo.write(
        "experiments/desk-gpui/crates/ui/Cargo.toml",
        "[package]\nname = \"ui\"\n[lints]\nrust.unsafe_code = \"forbid\"\n",
    );
    let ok_v = check_manifests_in_dir(ok_repo.path());
    assert!(ok_v.is_empty(), "unexpected manifest violations: {ok_v:?}");

    let bad_repo = TempDir::new("manifests-bad");
    bad_repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-provider-exec\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    bad_repo.write(
        "crates/af-provider-exec/Cargo.toml",
        "[package]\nname = \"af-provider-exec\"\n[lints]\nworkspace = true\n[dependencies]\nserde = \"1\"\n",
    );
    bad_repo.write(
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/foo\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    bad_repo.write(
        "server-rs/crates/foo/Cargo.toml",
        "[package]\nname = \"foo\"\n[lints.rust]\nrust.unsafe_code = \"forbid\"\n",
    );
    bad_repo.write(
        "experiments/desk-gpui/Cargo.toml",
        "[workspace]\nmembers = [\"crates/ui\"]\n",
    );
    bad_repo.write(
        "experiments/desk-gpui/crates/ui/Cargo.toml",
        "[package]\nname = \"ui\"\n",
    );
    let bad_v = check_manifests_in_dir(bad_repo.path());
    assert!(has_rule(&bad_v, "ADR-0006-PROVIDER-EXEC-ZERO-DEPS"));
    assert!(
        bad_v
            .iter()
            .any(|v| v.path == "server-rs/crates/foo/Cargo.toml" && v.rule == "ADR-0001-UNSAFE")
    );
    assert!(
        bad_v
            .iter()
            .any(|v| v.path == "experiments/desk-gpui/crates/ui/Cargo.toml"
                && v.rule == "ADR-0001-UNSAFE")
    );
}

#[test]
fn no_skipped_tests_across_all_four_languages() {
    for bad_rs in [
        "#[test]\n#[ignore]\nfn a() {}",
        "#[test]\n#[ignore = \"flaky on mac\"]\nfn a() {}",
        "#[test]\n#[cfg_attr(unix, ignore)]\nfn a() {}",
    ] {
        let diff = make_added_file_diff("server-rs/crates/sample/tests/t.rs", bad_rs);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected Rust skip violation for: {bad_rs}"
        );
    }

    let ok_rs = make_added_file_diff(
        "server-rs/crates/sample/tests/t.rs",
        "#[test]\n#[ignore = \"tracked in #184\"]\nfn a() {}",
    );
    assert!(lint_diff_text(&ok_rs, false).is_empty());

    for bad_ts in [
        "it.skip(\"a\", () => {});",
        "describe.only(\"a\", () => {});",
        "test.todo(\"a\");",
        "it.skipIf(cond)(\"a\", () => {});",
        "it.runIf(cond)(\"a\", () => {});",
        "test.fixme(\"a\", () => {});",
        "it.skip.each([1])(\"a\", () => {});",
        "it.only.each([1])(\"a\", () => {});",
        "it.todo.each([1])(\"a\", () => {});",
        "xit(\"a\", () => {});",
        "xdescribe(\"a\", () => {});",
        "fit(\"a\", () => {});",
        "test(\"a\", { skip: true }, () => {});",
        "test(\"a\", { todo: true }, () => {});",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/a.test.ts", bad_ts);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected TS skip violation for: {bad_ts}"
        );
    }

    let ok_ts = make_added_file_diff(
        "app/apps/web/src/lib/pager.ts",
        "export function page(n: number) { const q = { skip: n }; return exit(q); }",
    );
    assert!(lint_diff_text(&ok_ts, false).is_empty());

    for bad_kt in [
        "@Ignore\nfun a() {}",
        "@Ignored\nfun a() {}",
        "@Disabled(\"x\")\nfun a() {}",
        "@EnabledIfEnvironmentVariable(named = \"CI\", matches = \"1\")\nfun a() {}",
        "@EnabledOnOs(OS.MAC)\nfun a() {}",
        "\"t\".config(enabled = false) {}",
    ] {
        let diff = make_added_file_diff("mobile/android/app/src/test/java/ATest.kt", bad_kt);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected Kotlin skip violation for: {bad_kt}"
        );
    }

    for bad_swift in [
        "throw XCTSkip(\"pending\")",
        "try XCTSkipIf(true)",
        "XCTExpectFailure(\"known\")",
        "@Test(.disabled(\"flaky\"))\nfunc a() {}",
        "@Test(.enabled(if: false))\nfunc a() {}",
        "withKnownIssue { assert(true) }",
    ] {
        let diff = make_added_file_diff("mobile/ios/AgentFlowApp/Tests/ATests.swift", bad_swift);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected Swift skip violation for: {bad_swift}"
        );
    }
}

#[test]
fn ui_copy_and_external_ref_names_rules() {
    for (path, body) in [
        (
            "experiments/desk-gpui/crates/desk-gpui/src/settings_pane.rs",
            "pub fn title() -> &'static str { \"상태 뿌리 설정\" }",
        ),
        (
            "mobile/android/app/src/main/java/SettingsScreen.kt",
            "fun label() = \"Set AFDESK_HOME first\"",
        ),
        (
            "mobile/android/app/src/main/res/values/strings.xml",
            "<string name=\"err\">CODEDEN_TOKEN 누락</string>",
        ),
        (
            "mobile/ios/AgentFlowApp/SettingsView.swift",
            "public let msg = \"Check AGY_HOME path\"",
        ),
        (
            "app/apps/web/src/routes/settings.tsx",
            "export function View() { return <div>상태 뿌리</div>; }",
        ),
    ] {
        let diff = make_added_file_diff(path, body);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0003-UI-COPY"),
            "expected ADR-0003-UI-COPY for {path}: {body}"
        );
    }

    let ok_env_lookup = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/cli.rs",
        "pub fn home() -> Option<String> { std::env::var(\"AFDESK_HOME\").ok() }",
    );
    assert!(lint_diff_text(&ok_env_lookup, false).is_empty());

    for (path, body) in [
        (
            "experiments/desk-gpui/crates/desk-gpui/src/home_pane.rs",
            "pub fn title() -> &'static str { \"Welcome to CodeDen\" }",
        ),
        (
            "experiments/desk-gpui/crates/desk-gpui/src/home_pane.rs",
            "pub fn title() -> &'static str { \"Sync with OpenBot or Orca\" }",
        ),
        (
            "mobile/android/app/src/main/java/HomeScreen.kt",
            "fun subtitle() = \"Inspired by T3 Code and Linear\"",
        ),
        (
            "mobile/ios/AgentFlowApp/HomeView.swift",
            "public let subtitle = \"Open in ego-browser or Cursor\"",
        ),
        (
            "app/apps/web/src/routes/home.tsx",
            "export function Home() { return <h1>OpenDesign</h1>; }",
        ),
    ] {
        let diff = make_added_file_diff(path, body);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "ADR-0008-NO-EXTERNAL-REF-NAMES"
            ),
            "expected ADR-0008-NO-EXTERNAL-REF-NAMES for {path}: {body}"
        );
    }

    let ok_css_and_cookie = make_added_file_diff(
        "app/apps/web/src/routes/home.tsx",
        "export function Home() { return <button className=\"cursor-pointer bg-linear-to-r\">열기</button>; }",
    );
    assert!(lint_diff_text(&ok_css_and_cookie, false).is_empty());

    let ok_protocol_cookie = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/remote_attach.rs",
        "pub const COOKIE: &str = \"Set-Cookie: codeden_attach_1=ok\";",
    );
    assert!(lint_diff_text(&ok_protocol_cookie, false).is_empty());
}

#[test]
fn legacy_ts_freeze_design_system_ssot_and_provider_registry_rules() {
    let legacy_server = make_added_file_diff(
        "app/apps/server/src/new-route.ts",
        "export const route = \"/api/x\";",
    );
    assert!(has_rule(
        &lint_diff_text(&legacy_server, false),
        "ADR-0006-LEGACY-TS-FREEZE"
    ));
    assert!(lint_diff_text(&legacy_server, true).is_empty());

    let legacy_cli_delete =
        make_deleted_file_diff("app/apps/cli/src/old.ts", "export const old = 1;");
    assert!(lint_diff_text(&legacy_cli_delete, false).is_empty());

    let web_edit = make_added_file_diff("app/apps/web/src/lib/ok.ts", "export const ok = true;");
    assert!(lint_diff_text(&web_edit, false).is_empty());

    for (path, body) in [
        (
            "experiments/desk-gpui/crates/desk-gpui/src/home_pane.rs",
            "pub fn bg() { let _ = rgb(0x112233); }",
        ),
        (
            "experiments/desk-gpui/crates/desk-gpui/src/home_pane.rs",
            "pub fn bg() { let _ = Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }; }",
        ),
        (
            "app/apps/web/src/routes/home.tsx",
            "export const style = { color: \"#ff00aa\" };",
        ),
        (
            "app/apps/web/src/routes/home.css",
            ".card { background: rgba(0, 0, 0, 0.5); }",
        ),
    ] {
        let diff = make_added_file_diff(path, body);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0008-DESIGN-SYSTEM-SSOT"),
            "expected ADR-0008-DESIGN-SYSTEM-SSOT for {path}"
        );
    }

    for (path, body) in [
        (
            "experiments/desk-gpui/crates/desk-gpui/src/home_pane.rs",
            "pub fn bg(palette: Palette) { let _ = rgb(palette.bg); let _ = rgba(palette.line); }",
        ),
        (
            "app/apps/web/src/routes/home.css",
            ".card { color: rgb(var(--fg) / 0.8); }",
        ),
        (
            "experiments/desk-gpui/crates/desk-gpui/src/theme.rs",
            "pub fn bg() { let _ = rgb(0x112233); }",
        ),
        (
            "experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs",
            "pub fn bg() { let _ = hsla(0.0, 0.0, 0.0, 1.0); }",
        ),
        (
            "app/apps/web/src/components/ui/design-system.ts",
            "export const ACCENT = \"#112233\";",
        ),
        ("app/apps/web/src/index.css", ":root { --bg: #112233; }"),
    ] {
        let diff = make_added_file_diff(path, body);
        assert!(
            lint_diff_text(&diff, false).is_empty(),
            "expected SSOT allowlist for {path}"
        );
    }

    for bad_provider in [
        "pub fn f(id: &str) -> bool { id == \"claude\" }",
        "pub fn f(id: &str) -> bool { id != \"Codex\" }",
        "pub fn f(id: &str) -> bool { id.eq(\"agy\") }",
        "pub fn f(id: &str) -> bool { id.eq_ignore_ascii_case(\"claude-code\") }",
        "pub fn f(id: &str) -> bool { matches!(id, \"antigravity\") }",
        "pub fn f(id: &str) -> u8 { match id { \"agy\" => 1, _ => 0 } }",
    ] {
        let diff = make_added_file_diff(
            "server-rs/crates/af-desk-server/src/session_runner.rs",
            bad_provider,
        );
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0013-PROVIDER-REGISTRY"),
            "expected ADR-0013-PROVIDER-REGISTRY for: {bad_provider}"
        );
    }

    let ok_provider_mod = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/providers/claude.rs",
        "pub fn is_claude(id: &str) -> bool { id == \"claude\" }",
    );
    assert!(lint_diff_text(&ok_provider_mod, false).is_empty());

    let ok_model_discovery = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/model_discovery.rs",
        "pub fn is_agy(id: &str) -> bool { id == \"agy\" }",
    );
    assert!(lint_diff_text(&ok_model_discovery, false).is_empty());
}

#[test]
fn secret_hygiene_blocks_secrets_and_iterative_backups_but_allows_examples_and_deletions() {
    for bad_path in [
        "certs/server.pem",
        "mobile/ios/dist.p12",
        "mobile/android/release.keystore",
        "mobile/android/key.properties",
        "mobile/android/app/google-services.json",
        "mobile/ios/AgentFlowApp/GoogleService-Info.plist",
        ".env",
        ".env.production",
        ".env.local.bak~",
        "certs/server.pem.orig.bak",
        "ssh/id_ed25519.old.tmp",
        "config/client_secret_desktop.json",
        "config/oauth_auth_cache.json",
        "config/gcp_credentials.json.swp",
    ] {
        let diff = make_added_file_diff(bad_path, "secret");
        assert!(
            has_rule(&lint_diff_text(&diff, false), "AGENTS-SECRET-HYGIENE"),
            "expected AGENTS-SECRET-HYGIENE for {bad_path}"
        );
    }

    let binary_secret = "diff --git a/mobile/android/release.jks b/mobile/android/release.jks\nnew file mode 100644\nBinary files /dev/null and b/mobile/android/release.jks differ\n";
    assert!(has_rule(
        &lint_diff_text(binary_secret, false),
        "AGENTS-SECRET-HYGIENE"
    ));

    for ok_path in [".env.example", ".env.sample", ".env.template", ".env.dist"] {
        let diff = make_added_file_diff(ok_path, "FOO=bar");
        assert!(lint_diff_text(&diff, false).is_empty());
    }

    let deleted_secret = make_deleted_file_diff("certs/leaked.pem", "old");
    assert!(lint_diff_text(&deleted_secret, false).is_empty());
}

#[test]
fn p0_hard_rules_gpui_vertical_crush_full_auto_allow_always_ledger_write_and_use_effect() {
    let bad_crush = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/card.rs",
        r#"pub fn row() {
    let _ = div()
        .flex()
        .child(
            div()
                .min_w_0()
                .child("title"),
        )
        .child(
            div()
                .flex_shrink_0()
                .child("badge"),
        );
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&bad_crush, false),
        "ADR-0001-GPUI-VERTICAL-CRUSH"
    ));

    let one_line_crush = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/card.rs",
        "pub fn row() { let _ = div().flex().child(div().min_w_0().child(\"t\")).child(div().flex_shrink_0()); }",
    );
    assert!(has_rule(
        &lint_diff_text(&one_line_crush, false),
        "ADR-0001-GPUI-VERTICAL-CRUSH"
    ));

    let ok_crush_guarded = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/card.rs",
        r#"pub fn row() {
    let _ = div()
        .flex()
        .child(
            div()
                .min_w(px(80.0))
                .flex_1()
                .min_w_0()
                .child("title"),
        )
        .child(
            div()
                .flex_shrink_0()
                .child("badge"),
        );
}"#,
    );
    assert!(lint_diff_text(&ok_crush_guarded, false).is_empty());

    let bad_full_auto = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/providers/codex.rs",
        "pub fn args() -> Vec<&'static str> { vec![\"exec\", \"--full-auto\"] }",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_full_auto, false),
        "ADR-0011-0012-NO-FULL-AUTO-OR-ALLOW-ALWAYS"
    ));

    let bad_allow_always = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/agy_acp.rs",
        "pub const KINDS: [&str; 2] = [\"allow_once\", \"allow_always\"];",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_allow_always, false),
        "ADR-0011-0012-NO-FULL-AUTO-OR-ALLOW-ALWAYS"
    ));

    let bad_reject_always = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/agy_acp.rs",
        "pub const KINDS: [&str; 1] = [\"reject_always\"];",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_reject_always, false),
        "ADR-0011-0012-NO-FULL-AUTO-OR-ALLOW-ALWAYS"
    ));

    let ok_reject_filter = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/agy_acp.rs",
        r#"pub fn allowed(kind: &str) -> bool {
    kind != "allow_always" && kind != "reject_always"
}
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let _ = "allow_always";
    }
}"#,
    );
    assert!(lint_diff_text(&ok_reject_filter, false).is_empty());

    for bad_ledger in [
        "pub fn bad(dir: &std::path::Path) { let _ = std::fs::write(dir.join(\".agent-flow/ledger.jsonl\"), \"x\"); }",
        "pub async fn bad(dir: &std::path::Path) { let p = dir.join(\"ledger.jsonl\"); let _ = tokio::fs::write(&p, b\"x\").await; }",
        "pub fn bad(dir: &std::path::Path) { let _ = std::fs::File::create(dir.join(\"ledger.jsonl\")); }",
        "pub fn bad(dir: &std::path::Path) { let _ = std::fs::OpenOptions::new().append(true).open(dir.join(\"ledger.jsonl\")); }",
    ] {
        let diff = make_added_file_diff("server-rs/crates/af-desk-server/src/bad.rs", bad_ledger);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "AGENTS-NO-DIRECT-LEDGER-WRITE"
            ),
            "expected AGENTS-NO-DIRECT-LEDGER-WRITE for: {bad_ledger}"
        );
    }

    let ok_ledger_read = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/good.rs",
        "pub fn ok(dir: &std::path::Path) { let _ = std::fs::OpenOptions::new().read(true).open(dir.join(\".agent-flow/ledger.jsonl\")); }",
    );
    assert!(lint_diff_text(&ok_ledger_read, false).is_empty());

    for bad_effect in [
        "export function App() { useEffect(() => {}, []); return null; }",
        "export function App() { React.useEffect(() => {}, []); return null; }",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/routes/app.tsx", bad_effect);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-NEW-USEEFFECT"),
            "expected ADR-0001-NO-NEW-USEEFFECT for: {bad_effect}"
        );
    }

    let ok_effect_test = make_added_file_diff(
        "app/apps/web/src/routes/app.test.tsx",
        "import { useEffect } from \"react\";\nexport function T() { useEffect(() => {}, []); return null; }",
    );
    assert!(lint_diff_text(&ok_effect_test, false).is_empty());
}

#[test]
fn diff_with_full_file_context_tracks_cfg_test_boundaries() {
    let full_file = r#"pub fn prod() -> bool { true }
#[cfg(test)]
mod tests {
    #[test]
    fn allows_test_provider_match() {
        let id = "agy";
        assert!(id == "agy");
    }
}"#;
    let diff = "diff --git a/server-rs/crates/af-desk-server/src/helper.rs b/server-rs/crates/af-desk-server/src/helper.rs\n--- a/server-rs/crates/af-desk-server/src/helper.rs\n+++ b/server-rs/crates/af-desk-server/src/helper.rs\n@@ -5,3 +5,4 @@\n     fn allows_test_provider_match() {\n         let id = \"agy\";\n+        assert!(id == \"agy\");\n     }\n";
    let mut files = BTreeMap::new();
    files.insert(
        "server-rs/crates/af-desk-server/src/helper.rs".to_string(),
        full_file.to_string(),
    );
    let violations = lint_diff_text_with_files(diff, &files, false);
    assert!(
        violations.is_empty(),
        "unexpected violations: {violations:?}"
    );
}

#[test]
fn real_git_repo_cli_staged_base_invalid_ref_and_manifests() {
    let repo = TempDir::new("git-e2e");
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    repo.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-provider-exec\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    repo.write(
        "crates/af-provider-exec/Cargo.toml",
        "[package]\nname = \"af-provider-exec\"\n[lints]\nworkspace = true\n",
    );
    repo.write(
        "crates/af-provider-exec/src/lib.rs",
        "#![forbid(unsafe_code)]\npub fn ok() -> u8 { 1 }\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init"]);

    let root_str = repo.path().to_str().expect("utf8 path");

    let manifests_ok = run_cli(&["--check-manifests", "--repo-root", root_str], &[]);
    assert_eq!(manifests_ok.status.code(), Some(0));

    let bad_base = run_cli(
        &["--base", "nonexistent-ref-xyz", "--repo-root", root_str],
        &[],
    );
    assert_eq!(bad_base.status.code(), Some(2));

    run_git_cmd(repo.path(), &["checkout", "-b", "feat/test"]);
    repo.write(
        "crates/af-provider-exec/src/lib.rs",
        "#![forbid(unsafe_code)]\n// bad explanatory comment\npub fn ok() -> u8 { 1 }\n",
    );
    run_git_cmd(repo.path(), &["add", "crates/af-provider-exec/src/lib.rs"]);

    let staged_fail = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(staged_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&staged_fail.stderr).contains("[ADR-0001-NO-COMMENTS]"));

    repo.write(
        "crates/af-provider-exec/src/lib.rs",
        "#![forbid(unsafe_code)]\npub fn ok() -> u8 { 2 }\n",
    );
    run_git_cmd(repo.path(), &["add", "crates/af-provider-exec/src/lib.rs"]);
    let staged_ok = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(staged_ok.status.code(), Some(0));

    run_git_cmd(repo.path(), &["commit", "-m", "clean change"]);
    let base_ok = run_cli(
        &[
            "--base",
            "main",
            "--check-manifests",
            "--repo-root",
            root_str,
        ],
        &[],
    );
    assert_eq!(base_ok.status.code(), Some(0));

    repo.write("app/apps/server/src/x.ts", "export const x = 1;\n");
    run_git_cmd(repo.path(), &["add", "app/apps/server/src/x.ts"]);
    run_git_cmd(repo.path(), &["commit", "-m", "touch legacy ts"]);

    let legacy_fail = run_cli(&["--base", "main", "--repo-root", root_str], &[]);
    assert_eq!(legacy_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&legacy_fail.stderr).contains("[ADR-0006-LEGACY-TS-FREEZE]"));

    let legacy_env_ok = run_cli(
        &["--base", "main", "--repo-root", root_str],
        &[("ADR_ALLOW_LEGACY_TS", "1")],
    );
    assert_eq!(legacy_env_ok.status.code(), Some(0));

    repo.write(
        "crates/af-provider-exec/Cargo.toml",
        "[package]\nname = \"af-provider-exec\"\n[lints.rust]\nunsafe_code = \"warn\"\n",
    );
    let manifests_fail = run_cli(&["--check-manifests", "--repo-root", root_str], &[]);
    assert_eq!(manifests_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&manifests_fail.stderr).contains("[ADR-0001-UNSAFE]"));
}

#[test]
fn cli_usage_errors_diff_range_and_diff_file_modes() {
    let missing_mode = run_cli(&[], &[]);
    assert_eq!(missing_mode.status.code(), Some(2));

    let conflicting = run_cli(&["--staged", "--base", "main"], &[]);
    assert_eq!(conflicting.status.code(), Some(2));

    let flag_injection = run_cli(&["--base", "--help"], &[]);
    assert_eq!(flag_injection.status.code(), Some(2));

    let tmp = TempDir::new("diff-file");
    let bad_diff = make_added_file_diff(
        "mobile/android/app/src/main/java/Bad.kt",
        "// explanatory comment\n@file:SuppressLint(\"NewApi\")\nfun f() = 1",
    );
    tmp.write("sample.diff", &bad_diff);
    let diff_path = tmp.path().join("sample.diff");
    let out = run_cli(
        &[
            "--diff-file",
            diff_path.to_str().expect("utf8"),
            "--repo-root",
            tmp.path().to_str().expect("utf8"),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("[ADR-0001-NO-COMMENTS]"));
    assert!(stderr.contains("[ADR-0001-LINT-SUPPRESSION]"));
}

#[test]
fn real_git_repo_mobile_kotlin_and_swift_first_class_enforcement() {
    let repo = TempDir::new("git-mobile");
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    repo.write(
        "mobile/android/app/src/main/java/App.kt",
        "class App {\n    fun ok() = 1\n}\n",
    );
    repo.write(
        "mobile/ios/AgentFlowApp/App.swift",
        "public struct App {\n    public init() {}\n}\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init mobile"]);

    run_git_cmd(repo.path(), &["checkout", "-b", "feat/mobile"]);
    repo.write(
        "mobile/android/app/src/main/java/App.kt",
        "class App {\n    /** Bad */\n    @Composable private fun Bad() {}\n    fun label() = \"CodeDen\"\n}\n",
    );
    repo.write(
        "mobile/ios/AgentFlowApp/App.swift",
        "public struct App {\n    // swiftlint:disable all\n    public let title = \"상태 뿌리\"\n}\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "mobile violations"]);

    let root_str = repo.path().to_str().expect("utf8");
    let out = run_cli(&["--diff", "main..HEAD", "--repo-root", root_str], &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("[ADR-0001-NO-COMMENTS]"));
    assert!(stderr.contains("[ADR-0008-NO-EXTERNAL-REF-NAMES]"));
    assert!(stderr.contains("[ADR-0001-LINT-SUPPRESSION]"));
    assert!(stderr.contains("[ADR-0003-UI-COPY]"));
}
