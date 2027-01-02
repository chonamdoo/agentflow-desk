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

    for ok_swift in [
        "Button(\"a\") {}.disabled(isSending)",
        "Toggle(\"a\", isOn: $on).disabled(onSelect == nil || done)",
    ] {
        let diff =
            make_added_file_diff("mobile/ios/Packages/AgentFlowKit/Sources/V.swift", ok_swift);
        assert!(
            !has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "unexpected Swift skip violation for production SwiftUI: {ok_swift}"
        );
    }
    let prod_xctskip = make_added_file_diff(
        "mobile/ios/Packages/AgentFlowKit/Sources/V.swift",
        "throw XCTSkip(\"x\")",
    );
    assert!(has_rule(
        &lint_diff_text(&prod_xctskip, false),
        "ADR-0001-NO-SKIPPED-TESTS"
    ));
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
        for target in [path, "docs/design/nara/PARTS.md"] {
            let diff = make_added_file_diff(target, body);
            assert!(
                has_rule(
                    &lint_diff_text(&diff, false),
                    "ADR-0008-NO-EXTERNAL-REF-NAMES"
                ),
                "expected ADR-0008-NO-EXTERNAL-REF-NAMES for {target}: {body}"
            );
        }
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
                .min_w(px(dim::TITLE_MIN_W))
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
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/demo\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    repo.write(
        "server-rs/crates/demo/Cargo.toml",
        "[package]\nname = \"demo\"\n[lints]\nworkspace = true\n",
    );
    repo.write(
        "server-rs/crates/demo/src/lib.rs",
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
        "server-rs/crates/demo/src/lib.rs",
        "#![forbid(unsafe_code)]\n// bad explanatory comment\npub fn ok() -> u8 { 1 }\n",
    );
    run_git_cmd(repo.path(), &["add", "server-rs/crates/demo/src/lib.rs"]);

    let staged_fail = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(staged_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&staged_fail.stderr).contains("[ADR-0001-NO-COMMENTS]"));

    repo.write(
        "server-rs/crates/demo/src/lib.rs",
        "#![forbid(unsafe_code)]\npub fn ok() -> u8 { 2 }\n",
    );
    run_git_cmd(repo.path(), &["add", "server-rs/crates/demo/src/lib.rs"]);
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
        "server-rs/crates/demo/Cargo.toml",
        "[package]\nname = \"demo\"\n[lints.rust]\nunsafe_code = \"warn\"\n",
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

#[test]
fn m1_ts_arrows_in_parens_and_kotlin_swift_trailing_closures_reject_body_docs() {
    for ts_case in [
        "export const B = forwardRef((p, ref) => {\n  /** prose inside forwardRef */\n  return null;\n});",
        "export const C = memo(() => {\n  /** prose inside memo */\n  return null;\n});",
        "export default defineConfig(() => {\n  /** prose inside defineConfig */\n  return {};\n});",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/components/view.tsx", ts_case);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-COMMENTS"),
            "expected body doc rejection for TS case:\n{ts_case}"
        );
    }

    let kt_lazy = make_added_file_diff(
        "mobile/android/app/src/main/java/ViewModel.kt",
        "class Holder {\n    val x = lazy {\n        /** prose inside lazy */\n        1\n    }\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&kt_lazy, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let swift_vstack = make_added_file_diff(
        "mobile/ios/AgentFlowApp/HomeView.swift",
        "public func render() {\n    VStack {\n        /** prose inside VStack */\n        let _ = 1\n    }\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&swift_vstack, false),
        "ADR-0001-NO-COMMENTS"
    ));
}

#[test]
fn m2_jsx_text_apostrophes_and_urls_pass_while_real_comments_still_fail() {
    let clean_jsx = make_added_file_diff(
        "app/apps/web/src/routes/help.tsx",
        r#"export function Help() {
  return (
    <div>
      <p>Don't lose your session</p>
      <a>https://x.io</a>
    </div>
  );
}"#,
    );
    let clean_v = lint_diff_text(&clean_jsx, false);
    assert!(clean_v.is_empty(), "unexpected JSX violations: {clean_v:?}");

    let jsx_then_comment = make_added_file_diff(
        "app/apps/web/src/routes/help.tsx",
        r#"export function Help() {
  return (
    <div>
      <p>Don't lose your session</p>
      <a>https://x.io</a>
      {/* explanatory jsx comment */}
    </div>
  );
}
// trailing explanatory comment"#,
    );
    let comment_v = lint_diff_text(&jsx_then_comment, false);
    let comment_count = comment_v
        .iter()
        .filter(|v| v.rule == "ADR-0001-NO-COMMENTS")
        .count();
    assert_eq!(
        comment_count, 2,
        "expected 2 real comments caught: {comment_v:?}"
    );

    let jsx_bad_copy = make_added_file_diff(
        "app/apps/web/src/routes/help.tsx",
        r#"export function Help() {
  return (
    <div>
      <p>Don't use CodeDen</p>
      <span>상태 뿌리</span>
    </div>
  );
}"#,
    );
    let bad_copy_v = lint_diff_text(&jsx_bad_copy, false);
    assert!(has_rule(&bad_copy_v, "ADR-0008-NO-EXTERNAL-REF-NAMES"));
    assert!(has_rule(&bad_copy_v, "ADR-0003-UI-COPY"));
}

#[test]
fn m3_unconditional_lint_suppression_ban_and_formatter_only_exemptions() {
    for bad_rs in [
        "#[allow(clippy::too_many_arguments)]\npub fn f() {}",
        "#[expect(clippy::too_many_arguments)]\npub fn f() {}",
        "#[allow(dead_code)]\nfn f() {}",
        "#[allow(clippy::all)]\npub fn f() {}",
        "#[allow(clippy::too_many_arguments, dead_code)]\npub fn f() {}",
    ] {
        let diff = make_added_file_diff("server-rs/crates/sample/src/lib.rs", bad_rs);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected unconditional suppression ban for: {bad_rs}"
        );
    }

    for bad_ts in [
        "// biome-ignore lint/style/useConst: external contract\nexport let a = 1;",
        "// biome-ignore lint/suspicious/noExplicitAny: x\nexport const b: any = 1;",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/lib/a.ts", bad_ts);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected unconditional biome-ignore ban for: {bad_ts}"
        );
    }

    for bad_kt in [
        "@Suppress(\"TooManyFunctions\")\nclass A",
        "@[Suppress(\"UNUSED\") Composable]\nfun view() {}",
    ] {
        let diff = make_added_file_diff("mobile/android/app/src/main/java/A.kt", bad_kt);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected unconditional Kotlin @Suppress ban for: {bad_kt}"
        );
    }

    for bad_py in [
        "x = 1  # noqa: F401",
        "x = 1  # type: ignore[assignment]",
        "x = 1  # pyright: ignore[reportGeneralTypeIssues]",
        "x = 1  # pyre-ignore",
    ] {
        let diff = make_added_file_diff("scripts/tool.py", bad_py);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-LINT-SUPPRESSION"),
            "expected Python suppression ban for: {bad_py}"
        );
    }

    let ok_rustfmt = make_added_file_diff(
        "server-rs/crates/sample/src/lib.rs",
        "#[rustfmt::skip]\npub const TABLE: [u8; 4] = [1, 2, 3, 4];",
    );
    assert!(lint_diff_text(&ok_rustfmt, false).is_empty());

    let ok_prettier = make_added_file_diff(
        "app/apps/web/src/lib/a.ts",
        "// prettier-ignore\nexport const MATRIX = [1, 0, 0, 1];",
    );
    assert!(lint_diff_text(&ok_prettier, false).is_empty());
}

#[test]
fn m4_ts_test_skip_receiver_scoping_avoids_false_positives() {
    let ok_test_calls = make_added_file_diff(
        "app/apps/web/src/math.test.ts",
        r#"it("adds two numbers", () => {
  const rows = q.skip("cursor");
  const fitted = model.fit(rows);
  fitAddon.fit();
  const opts = { skip: 10 };
  expect(fitted.length + opts.skip).toBeGreaterThan(0);
});"#,
    );
    let ok_v = lint_diff_text(&ok_test_calls, false);
    assert!(ok_v.is_empty(), "unexpected false positives: {ok_v:?}");

    for bad_ts in [
        "it.skip(\"a\", () => {});",
        "test.only(\"a\", () => {});",
        "test.concurrent.skip(\"a\", () => {});",
        "fit(\"a\", () => {});",
        "xit(\"a\", () => {});",
        "test(\"a\", { skip: true }, () => {});",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/math.test.ts", bad_ts);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected TS skip violation for: {bad_ts}"
        );
    }
}

#[test]
fn m5_direct_ledger_write_tracks_distant_const_and_covers_desk_gpui() {
    let mut lines = vec!["const LEDGER: &str = \"ledger.jsonl\";".to_string()];
    for idx in 0..25 {
        lines.push(format!("pub fn pad_{idx}() -> usize {{ {idx} }}"));
    }
    lines.push("pub fn write_bad(dir: &std::path::Path) {".to_string());
    lines.push("    let target = dir.join(LEDGER);".to_string());
    lines.push("    let _ = std::fs::write(&target, \"{}\");".to_string());
    lines.push("}".to_string());
    let distant_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/distant.rs",
        &lines.join("\n"),
    );
    assert!(has_rule(
        &lint_diff_text(&distant_diff, false),
        "AGENTS-NO-DIRECT-LEDGER-WRITE"
    ));

    let gpui_ledger = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/bad_ledger.rs",
        "pub fn write_bad(dir: &std::path::Path) {\n    let _ = std::fs::write(dir.join(\".agent-flow/ledger.jsonl\"), \"x\");\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&gpui_ledger, false),
        "AGENTS-NO-DIRECT-LEDGER-WRITE"
    ));
}

#[test]
fn minors_short_hex_ts_refs_swift_setter_kotlin_multi_annot_net_use_effect_and_test_paths() {
    for (path, body) in [
        ("app/apps/web/src/routes/home.css", ".btn { color: #fff; }"),
        (
            "app/apps/web/src/routes/home.tsx",
            "export const c = \"#ffff\";",
        ),
    ] {
        let diff = make_added_file_diff(path, body);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0008-DESIGN-SYSTEM-SSOT"),
            "expected short hex rejection for {path}: {body}"
        );
    }

    let ok_ts_ref = make_added_file_diff(
        "app/apps/web/src/vite-env.d.ts",
        "/// <reference types=\"vite/client\" />\nexport {};",
    );
    assert!(lint_diff_text(&ok_ts_ref, false).is_empty());

    let ok_swift_setter = make_added_file_diff(
        "mobile/ios/AgentFlowApp/State.swift",
        "public struct State {\n    /// Public readable value.\n    private(set) public var count: Int = 0\n}",
    );
    assert!(lint_diff_text(&ok_swift_setter, false).is_empty());

    let bad_swift_internal_setter = make_added_file_diff(
        "mobile/ios/AgentFlowApp/State.swift",
        "public struct State {\n    /// Internal getter.\n    private(set) var count: Int = 0\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_swift_internal_setter, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let bad_kt_multi_annot = make_added_file_diff(
        "mobile/android/app/src/main/java/Ui.kt",
        "/** Secret */\n@[JvmStatic Composable] private fun Secret() {}",
    );
    assert!(has_rule(
        &lint_diff_text(&bad_kt_multi_annot, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let ok_kt_multi_annot = make_added_file_diff(
        "mobile/android/app/src/main/java/Ui.kt",
        "/** Public */\n@[JvmStatic Composable] fun PublicView() {}",
    );
    assert!(lint_diff_text(&ok_kt_multi_annot, false).is_empty());

    let edit_existing_effect = concat!(
        "diff --git a/app/apps/web/src/routes/home.tsx b/app/apps/web/src/routes/home.tsx\n",
        "--- a/app/apps/web/src/routes/home.tsx\n",
        "+++ b/app/apps/web/src/routes/home.tsx\n",
        "@@ -1,4 +1,4 @@\n",
        " export function Home({ a, b }: { a: number; b: number }) {\n",
        "-  useEffect(() => { run(a); }, [a]);\n",
        "+    useEffect(() => { run(a, b); }, [a, b]);\n",
        "   return null;\n",
        " }\n",
    );
    assert!(
        lint_diff_text(edit_existing_effect, false).is_empty(),
        "re-indenting/updating existing useEffect should pass"
    );

    let net_new_effect = concat!(
        "diff --git a/app/apps/web/src/routes/home.tsx b/app/apps/web/src/routes/home.tsx\n",
        "--- a/app/apps/web/src/routes/home.tsx\n",
        "+++ b/app/apps/web/src/routes/home.tsx\n",
        "@@ -1,4 +1,5 @@\n",
        " export function Home({ a, b }: { a: number; b: number }) {\n",
        "-  useEffect(() => { run(a); }, [a]);\n",
        "+  useEffect(() => { run(a, b); }, [a, b]);\n",
        "+  useEffect(() => { run(b); }, [b]);\n",
        "   return null;\n",
        " }\n",
    );
    assert!(has_rule(
        &lint_diff_text(net_new_effect, false),
        "ADR-0001-NO-NEW-USEEFFECT"
    ));

    let latest_kt = make_added_file_diff(
        "mobile/android/app/src/main/java/Latest.kt",
        "fun label() = \"CodeDen\"",
    );
    assert!(has_rule(
        &lint_diff_text(&latest_kt, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));

    let prod_regressions = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-gpui/src/sync_regressions.rs",
        "pub fn label() -> &'static str { \"CodeDen\" }",
    );
    assert!(has_rule(
        &lint_diff_text(&prod_regressions, false),
        "ADR-0008-NO-EXTERNAL-REF-NAMES"
    ));
}

#[test]
fn b1_check_adr_ci_stage7_runs_rust_repo_guards_and_fails_closed() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script_src = manifest_dir
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .join("tools/check-adr-ci.sh");
    let script_body = fs::read_to_string(&script_src).expect("read tools/check-adr-ci.sh");

    let sandbox = TempDir::new("ci-stage7");
    sandbox.write("tools/check-adr-ci.sh", &script_body);
    let mut tracked_py = String::new();
    for rel in script_body
        .lines()
        .skip_while(|line| *line != "STAGE10_DEV_PYTHON_FILES=(")
        .skip(1)
        .take_while(|line| *line != ")")
    {
        let rel = rel.trim().trim_matches('"');
        sandbox.write(rel, "");
        tracked_py.push_str(rel);
        tracked_py.push('\n');
    }
    sandbox.write("tracked-py.txt", &tracked_py);
    let mut mock_lib_tests = String::from("mock_test: test\n");
    for filter in script_body
        .lines()
        .skip_while(|line| *line != "SERVER_LIB_TEST_FILTERS=(")
        .skip(1)
        .take_while(|line| *line != ")")
    {
        let filter = filter.trim().trim_matches('"');
        if !filter.is_empty() {
            mock_lib_tests.push_str(filter);
            mock_lib_tests.push_str(": test\n");
        }
    }
    sandbox.write("mock-lib-tests.txt", &mock_lib_tests);
    sandbox.write(
        "tools/lint-diff.sh",
        "#!/bin/sh\nif [ \"${MOCK_FAIL_REPO_GUARDS:-0}\" = \"1\" ]; then\n  for a in \"$@\"; do\n    if [ \"$a\" = \"--check-repo-guards\" ]; then\n      echo \"mock repo guards failure\" >&2\n      exit 1\n    fi\n  done\nfi\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/release/af-desk-tools",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/dist/af-desk-server",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/release/af-journey-runner",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/debug/af-desk-server",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/debug/af-desk-tools",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write(
        "server-rs/target/debug/af-feature-map-check",
        "#!/bin/sh\nexit 0\n",
    );
    sandbox.write("bin/pnpm", "#!/bin/sh\nexit 0\n");
    sandbox.write("bin/node", "#!/bin/sh\nexit 0\n");
    sandbox.write(
        "bin/cargo",
        "#!/bin/sh\ncat \"$(dirname \"$0\")/../mock-lib-tests.txt\"\nexit 0\n",
    );
    sandbox.write("bin/rustfmt", "#!/bin/sh\nexit 0\n");
    sandbox.write(
        "bin/git",
        "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = \"merge-base\" ]; then echo deadbeef; exit 0; fi\n  if [ \"$a\" = \"diff\" ]; then exit 0; fi\n  if [ \"$a\" = \"*.py\" ]; then cat \"$(dirname \"$0\")/../tracked-py.txt\"; exit 0; fi\ndone\nexit 0\n",
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for rel in [
            "tools/check-adr-ci.sh",
            "tools/lint-diff.sh",
            "server-rs/target/release/af-desk-tools",
            "server-rs/target/dist/af-desk-server",
            "server-rs/target/release/af-journey-runner",
            "server-rs/target/debug/af-desk-server",
            "server-rs/target/debug/af-desk-tools",
            "server-rs/target/debug/af-feature-map-check",
            "bin/pnpm",
            "bin/node",
            "bin/cargo",
            "bin/rustfmt",
            "bin/git",
        ] {
            let p = sandbox.path().join(rel);
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod +x");
        }
    }

    let path_env = format!("{}:/usr/bin:/bin", sandbox.path().join("bin").display());
    let script_path = sandbox.path().join("tools/check-adr-ci.sh");

    let ci_ok = Command::new("bash")
        .arg(&script_path)
        .args(["--base", "main"])
        .env("PATH", &path_env)
        .env("CI", "true")
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run check-adr-ci with CI=true without vitest");
    assert_eq!(
        ci_ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ci_ok.stderr)
    );
    let ci_stdout = String::from_utf8_lossy(&ci_ok.stdout);
    assert!(ci_stdout.contains("[stage 7/12] Rust repo guards"));
    assert!(ci_stdout.contains("all 12 stages passed"));

    let guards_fail = Command::new("bash")
        .arg(&script_path)
        .args(["--base", "main", "--strict"])
        .env("PATH", &path_env)
        .env("MOCK_FAIL_REPO_GUARDS", "1")
        .env_remove("CI")
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run check-adr-ci when Stage 7 repo guards fail");
    assert_eq!(guards_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&guards_fail.stdout).contains("[stage 7/12]"));
    assert!(String::from_utf8_lossy(&guards_fail.stderr).contains("mock repo guards failure"));
}

#[test]
fn round3_major1_ts_multi_arg_constructor_and_destructured_params_preserve_body() {
    for ts_case in [
        "export function f(a: number, b: number) {\n  /** prose */\n  const x = a + b;\n  return x;\n}",
        "export class C {\n  constructor(private a: number, private b: number) {\n    /** prose */\n    const x = a + b;\n    void x;\n  }\n}",
        "export function g({ a, b }: { a: number; b: number }) {\n  /** prose */\n  const x = a + b;\n  return x;\n}",
        "export const B = forwardRef((p, ref) => {\n  /** prose */\n  return null;\n});",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/components/sample.tsx", ts_case);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-COMMENTS"),
            "expected body doc rejection for TS case:\n{ts_case}"
        );
    }
}

#[test]
fn round3_major2_tsx_generic_type_and_interface_do_not_swallow_following_comments() {
    let type_generic = make_added_file_diff(
        "app/apps/web/src/components/types.tsx",
        "export type Fn = <T>(x: T) => T;\n// narrative comment\n",
    );
    assert!(has_rule(
        &lint_diff_text(&type_generic, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let iface_generic = make_added_file_diff(
        "app/apps/web/src/components/types.tsx",
        "export interface P {\n  map: <T>(v: T) => T;\n}\n// eslint-disable-next-line\n",
    );
    assert!(has_rule(
        &lint_diff_text(&iface_generic, false),
        "ADR-0001-LINT-SUPPRESSION"
    ));

    let generic_const_then_jsx = make_added_file_diff(
        "app/apps/web/src/components/view.tsx",
        r#"export type Fn = <T>(x: T) => T;
export function View() {
  return (
    <div>
      <p>Don't</p>
      <a>https://x.io</a>
    </div>
  );
}"#,
    );
    let v = lint_diff_text(&generic_const_then_jsx, false);
    assert!(
        v.is_empty(),
        "unexpected JSX violations after generic type: {v:?}"
    );
}

#[test]
fn round3_minor1_ts_test_context_skips_and_multiline_options() {
    for bad_test in [
        "it(\"a\", (ctx) => {\n  ctx.skip();\n});",
        "test(\"a\", (t) => {\n  t.skip();\n});",
        "it(\"a\", function () {\n  this.skip();\n});",
        "test(\n  \"a\",\n  {\n    skip: true,\n  },\n  () => {},\n);",
        "test(\n  \"a\",\n  {\n    todo: true,\n  },\n);",
        "test(\n  \"a\",\n  {\n    skip: isCi,\n  },\n  () => {},\n);",
    ] {
        let diff = make_added_file_diff("app/apps/web/src/ctx.test.ts", bad_test);
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0001-NO-SKIPPED-TESTS"),
            "expected TS test-skip violation for:\n{bad_test}"
        );
    }

    let ok_non_test_receivers = make_added_file_diff(
        "app/apps/web/src/ctx.test.ts",
        r#"it("keeps non-test receivers clean", () => {
  const rows = q.skip("cursor");
  const fitted = model.fit(rows);
  expect(fitted.length).toBeGreaterThan(0);
});"#,
    );
    assert!(lint_diff_text(&ok_non_test_receivers, false).is_empty());
}

#[test]
fn round3_minor2_rust_let_some_pattern_does_not_register_some_as_ledger_ident() {
    let safe_some_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/safe_some.rs",
        r#"pub fn read_then_write_other(other: Option<&str>, other_path: &std::path::Path) {
    let Some(dir) = find_dir("ledger.jsonl") else {
        return;
    };
    let _ = dir;
    if let Some(x) = other {
        let _ = std::fs::write(other_path, x);
    }
}"#,
    );
    let safe_v = lint_diff_text(&safe_some_diff, false);
    assert!(
        safe_v.is_empty(),
        "unexpected false positive on Some: {safe_v:?}"
    );

    let bad_unwrapped_dir = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/bad_some.rs",
        r#"pub fn write_unwrapped() {
    let Some(dir) = find_dir("ledger.jsonl") else {
        return;
    };
    let _a = 1;
    let _b = 2;
    let _c = 3;
    let _d = 4;
    let _e = 5;
    let _f = 6;
    let _g = 7;
    let _ = std::fs::write(dir, "bad");
}"#,
    );
    assert!(has_rule(
        &lint_diff_text(&bad_unwrapped_dir, false),
        "AGENTS-NO-DIRECT-LEDGER-WRITE"
    ));
}

#[test]
fn tsx_jsx_paren_text_and_type_annotation_generics_and_non_test_skip_objects() {
    let valid_jsx_paren_text = make_added_file_diff(
        "app/apps/web/src/components/af/banner.tsx",
        r#"export function Banner(props: { run: string; n: number; ok: boolean }) {
  const link = <p>(see https://x.io)</p>;
  const quote = <p>(Don't)</p>;
  const nested = <div><span>({props.n})</span> won't</div>;
  const scoped = <span className="opacity-75">({props.run})</span>;
  const ternary = props.ok ? <p>(a)</p> : <span>(b)</span>;
  return <div>{link}{quote}{nested}{scoped}{ternary}</div>;
}"#,
    );
    let jsx_v = lint_diff_text(&valid_jsx_paren_text, false);
    assert!(
        jsx_v.is_empty(),
        "valid JSX with leading '(' text should pass: {jsx_v:?}"
    );

    let type_annotated_generic = make_added_file_diff(
        "app/apps/web/src/components/af/typed.tsx",
        "export const cb: <T>(x: T) => T = (x) => x;\n// bad comment after annotated generic\n",
    );
    assert!(has_rule(
        &lint_diff_text(&type_annotated_generic, false),
        "ADR-0001-NO-COMMENTS"
    ));

    let fixture_objects = make_added_file_diff(
        "app/apps/web/src/fixtures.test.ts",
        r#"describe("fixtures", function () {
  const filter = { todo: true, done: false };
  paginate({
    skip: offset,
  });
  expect(filter.todo).toBe(true);
});"#,
    );
    let fixture_v = lint_diff_text(&fixture_objects, false);
    assert!(
        fixture_v.is_empty(),
        "non-test skip/todo object properties should pass: {fixture_v:?}"
    );
}

#[test]
fn rejection_code_negative_test_pairing_blocks_untested_4xx_and_allows_verified_tests() {
    let untested_single = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn handle(ctx: &Ctx) -> Resp { ctx.err(StatusCode::FORBIDDEN, \"sample_denied\", \"no\") }",
    );
    assert!(has_rule(
        &lint_diff_text(&untested_single, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let untested_multiline = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn handle(ctx: &Ctx) -> Resp {\n    ctx.err(\n        http::StatusCode::BAD_REQUEST,\n        \"multiline_bad_input\",\n        \"bad\",\n    )\n}",
    );
    assert!(has_rule(
        &lint_diff_text(&untested_multiline, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let comment_only_gaming = format!(
        "{}{}",
        untested_single,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/tests/sample_api.rs",
            "#[test]\nfn t() {\n    assert_eq!(1, 1);\n    // \"sample_denied\"\n}"
        )
    );
    assert!(has_rule(
        &lint_diff_text(&comment_only_gaming, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let no_assert_test = format!(
        "{}{}",
        untested_single,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/tests/sample_api.rs",
            "const CODE: &str = \"sample_denied\";\n#[test]\nfn t() { let _ = CODE; }"
        )
    );
    assert!(has_rule(
        &lint_diff_text(&no_assert_test, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let unrelated_assert_bypass = format!(
        "{}{}",
        untested_single,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/tests/sample_api.rs",
            "#[test]\nfn t() {\n    assert_eq!(1, 1);\n    let _ = \"sample_denied\";\n}"
        )
    );
    assert!(has_rule(
        &lint_diff_text(&unrelated_assert_bypass, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let untested_json_error = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn handle() -> Resp { json_error(StatusCode::FORBIDDEN, \"json_err_denied\", \"no\") }",
    );
    assert!(has_rule(
        &lint_diff_text(&untested_json_error, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let untested_tuple_error = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn validate() -> Result<(), (StatusCode, &'static str, String)> { Err((StatusCode::BAD_REQUEST, \"tuple_bad_input\", \"bad\".to_string())) }",
    );
    assert!(has_rule(
        &lint_diff_text(&untested_tuple_error, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let untested_const_code = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "const ERR_DUP: &str = \"const_dup_code\";\npub fn handle(ctx: &Ctx) -> Resp { ctx.err(StatusCode::CONFLICT, ERR_DUP, \"dup\") }",
    );
    assert!(has_rule(
        &lint_diff_text(&untested_const_code, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let deleted_existing_test_diff = format!(
        "{}{}",
        untested_single,
        make_deleted_file_diff(
            "server-rs/crates/af-desk-server/tests/existing.rs",
            "#[test]\nfn checks_existing() { assert_eq!(err_code(), \"sample_denied\"); }\n"
        )
    );
    let mut existing_before_delete = BTreeMap::new();
    existing_before_delete.insert(
        "server-rs/crates/af-desk-server/tests/existing.rs".to_string(),
        "#[test]\nfn checks_existing() { assert_eq!(err_code(), \"sample_denied\"); }\n"
            .to_string(),
    );
    assert!(has_rule(
        &lint_diff_text_with_files(&deleted_existing_test_diff, &existing_before_delete, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let renamed_test_removing_code = format!(
        "{}diff --git a/server-rs/crates/af-desk-server/tests/existing.rs b/server-rs/crates/af-desk-server/tests/renamed.rs\nrename from server-rs/crates/af-desk-server/tests/existing.rs\nrename to server-rs/crates/af-desk-server/tests/renamed.rs\n--- a/server-rs/crates/af-desk-server/tests/existing.rs\n+++ b/server-rs/crates/af-desk-server/tests/renamed.rs\n@@ -1,2 +1,2 @@\n #[test]\n-fn checks_existing() {{ assert_eq!(err_code(), \"sample_denied\"); }}\n+fn checks_existing() {{ assert_eq!(err_code(), \"other_code\"); }}\n",
        untested_single
    );
    assert!(has_rule(
        &lint_diff_text_with_files(&renamed_test_removing_code, &existing_before_delete, false),
        "ADR-0001-REJECTION-TEST-PAIRING"
    ));

    let src_tests_rs_file = format!(
        "{}{}",
        untested_single,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/src/routes_batch3/tests.rs",
            "#[test]\nfn verifies() { assert_eq!(err_code(), \"sample_denied\"); }"
        )
    );
    assert!(lint_diff_text(&src_tests_rs_file, false).is_empty());

    let paired_integration = format!(
        "{}{}",
        untested_single,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/tests/sample_api.rs",
            "#[test]\nfn rejects_sample_denied() {\n    let body = serde_json::json!({\"error\": {\"code\": \"sample_denied\"}});\n    assert_eq!(body[\"error\"][\"code\"], \"sample_denied\");\n}"
        )
    );
    let paired_v = lint_diff_text(&paired_integration, false);
    assert!(
        paired_v.is_empty(),
        "expected paired test to pass: {paired_v:?}"
    );

    let paired_table_driven = format!(
        "{}{}",
        untested_multiline,
        make_added_file_diff(
            "server-rs/crates/af-desk-server/tests/sample_api.rs",
            "#[test]\nfn rejects_table() {\n    for code in [\"multiline_bad_input\"] {\n        assert_eq!(code, \"multiline_bad_input\");\n    }\n}"
        )
    );
    let table_v = lint_diff_text(&paired_table_driven, false);
    assert!(
        table_v.is_empty(),
        "expected table-driven test to pass: {table_v:?}"
    );

    let paired_cfg_test = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn handle(ctx: &Ctx) -> Resp { ctx.err(StatusCode::CONFLICT, \"unit_tested_conflict\", \"dup\") }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn rejects_conflict() {\n        assert_eq!(\"unit_tested_conflict\", \"unit_tested_conflict\");\n    }\n}",
    );
    let cfg_v = lint_diff_text(&paired_cfg_test, false);
    assert!(
        cfg_v.is_empty(),
        "expected #[cfg(test)] pairing to pass: {cfg_v:?}"
    );

    let mut pre_existing_files = BTreeMap::new();
    pre_existing_files.insert(
        "server-rs/crates/af-desk-server/tests/existing.rs".to_string(),
        "#[test]\nfn checks_existing() { assert_eq!(err_code(), \"sample_denied\"); }\n"
            .to_string(),
    );
    let pre_existing_v = lint_diff_text_with_files(&untested_single, &pre_existing_files, false);
    assert!(
        pre_existing_v.is_empty(),
        "expected existing test file to satisfy pairing: {pre_existing_v:?}"
    );

    let five_xx_and_dynamic = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn handle(ctx: &Ctx, code: &str) -> Resp {\n    if code.is_empty() {\n        return ctx.err(StatusCode::BAD_GATEWAY, \"upstream_failed\", \"bad gw\");\n    }\n    ctx.err(StatusCode::CONFLICT, code, \"dynamic\")\n}",
    );
    assert!(lint_diff_text(&five_xx_and_dynamic, false).is_empty());

    let err_only_inside_cfg_test = make_added_file_diff(
        "server-rs/crates/af-desk-server/src/routes_batch3/sample.rs",
        "pub fn ok() -> u8 { 1 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn helper_err() {\n        let _ = ctx.err(StatusCode::BAD_REQUEST, \"only_in_test_block\", \"x\");\n    }\n}",
    );
    assert!(lint_diff_text(&err_only_inside_cfg_test, false).is_empty());
}

#[test]
fn real_git_repo_staged_rejection_pairing_rejects_unstaged_test_bypass() {
    let repo = TempDir::new("git-rejection-pairing");
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    repo.write(
        "server-rs/crates/af-desk-server/src/lib.rs",
        "pub fn ok() -> u8 { 1 }\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init"]);

    repo.write(
        "server-rs/crates/af-desk-server/src/routes.rs",
        "pub fn route(ctx: &Ctx) -> Resp { ctx.err(StatusCode::BAD_REQUEST, \"strict_staged_code\", \"bad\") }\n",
    );
    repo.write(
        "server-rs/crates/af-desk-server/tests/routes_api.rs",
        "#[test]\nfn verifies_strict_staged_code() { assert_eq!(get_code(), \"strict_staged_code\"); }\n",
    );
    run_git_cmd(
        repo.path(),
        &["add", "server-rs/crates/af-desk-server/src/routes.rs"],
    );

    let root_str = repo.path().to_str().expect("utf8 path");
    let unstaged_test_fail = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(unstaged_test_fail.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&unstaged_test_fail.stderr)
            .contains("[ADR-0001-REJECTION-TEST-PAIRING]")
    );

    run_git_cmd(
        repo.path(),
        &["add", "server-rs/crates/af-desk-server/tests/routes_api.rs"],
    );
    let staged_paired_ok = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(
        staged_paired_ok.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&staged_paired_ok.stderr)
    );

    run_git_cmd(repo.path(), &["commit", "-m", "add paired route"]);

    let diff_range_ok = run_cli(&["--diff", "HEAD~1..HEAD", "--repo-root", root_str], &[]);
    assert_eq!(
        diff_range_ok.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&diff_range_ok.stderr)
    );

    run_git_cmd(repo.path(), &["checkout", "-b", "feat/base-untracked"]);
    repo.write(
        "server-rs/crates/af-desk-server/src/base_route.rs",
        "pub fn r(ctx: &Ctx) -> Resp { ctx.err(StatusCode::FORBIDDEN, \"untracked_base_code\", \"no\") }\n",
    );
    run_git_cmd(
        repo.path(),
        &["add", "server-rs/crates/af-desk-server/src/base_route.rs"],
    );
    run_git_cmd(repo.path(), &["commit", "-m", "add untested route"]);
    repo.write(
        "server-rs/crates/af-desk-server/tests/untracked_api.rs",
        "#[test]\nfn t() { assert_eq!(get_code(), \"untracked_base_code\"); }\n",
    );
    let base_untracked_fail = run_cli(&["--base", "main", "--repo-root", root_str], &[]);
    assert_eq!(base_untracked_fail.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&base_untracked_fail.stderr)
            .contains("[ADR-0001-REJECTION-TEST-PAIRING]")
    );

    run_git_cmd(
        repo.path(),
        &[
            "add",
            "server-rs/crates/af-desk-server/tests/untracked_api.rs",
        ],
    );
    let base_tracked_ok = run_cli(&["--base", "main", "--repo-root", root_str], &[]);
    assert_eq!(
        base_tracked_ok.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&base_tracked_ok.stderr)
    );
}

#[test]
fn python_lexer_ignores_suppression_in_triple_quoted_strings_but_blocks_real_comments() {
    let safe_diff = make_added_file_diff(
        "scripts/example.py",
        r#"DOC = """
This fixture explains why # noqa: E501 and # type: ignore are forbidden.
'''nested quotes'''
"""
RAW = r'''
also # pyright: ignore inside raw triple single quotes
'''
val = 10 // 2
"#,
    );
    let safe_v = lint_diff_text(&safe_diff, false);
    assert!(
        safe_v.is_empty(),
        "triple-quoted strings and integer division must not trigger: {safe_v:?}"
    );

    let bad_diff = make_added_file_diff(
        "scripts/bad.py",
        "x = 1  # noqa: F401\ny = 2  # type: ignore[assignment]\n",
    );
    let bad_v = lint_diff_text(&bad_diff, false);
    assert_eq!(
        bad_v.len(),
        2,
        "expected 2 python suppression violations: {bad_v:?}"
    );
    assert!(bad_v.iter().all(|v| v.rule == "ADR-0001-LINT-SUPPRESSION"));
}

const GPUI_PANE: &str = "experiments/desk-gpui/crates/desk-gpui/src/settings_pane.rs";
const DIRECT_DESIGN_VALUE: &str = "gpui-direct-design-value";

fn direct_design_values(path: &str, body: &str) -> Vec<Violation> {
    lint_diff_text(&make_added_file_diff(path, body), false)
        .into_iter()
        .filter(|v| v.rule == DIRECT_DESIGN_VALUE)
        .collect()
}

#[test]
fn gpui_direct_design_value_flags_each_pattern_class() {
    for (pattern, body) in [
        ("P1", "fn f() -> Div { div().p(px(13.0)) }"),
        ("P1", "fn f() -> Div { div().p(px(space::S2U * 2.0)) }"),
        ("P1", "fn f() -> Div { div().text_size(px(11.5)) }"),
        ("P1", "fn f() -> Div { div().w(rems(0.5)) }"),
        ("P1", "fn f() -> Div { div().line_height(px(18.0)) }"),
        ("P1", "fn f() -> Div { div().opacity(0.45) }"),
        ("P1", "fn f() -> Size<Pixels> { size(px(12.0), px(18.0)) }"),
        (
            "P1",
            "fn f() -> Point<Pixels> { gpui::point(px(4.0), px(6.0)) }",
        ),
        ("P1", "fn f(w: Pixels) -> Pixels { px(w.max(12.0)) }"),
        ("P1", "fn f() -> Div { div().w(px(\n    240.0,\n)) }"),
        (
            "P1",
            "fn f(on: bool) -> Div { div().opacity(if on { 1.0 } else { 0.5 }) }",
        ),
        (
            "P2",
            "const PAD: f32 = 13.0;\nfn f() -> Div { div().p(px(PAD)) }",
        ),
        (
            "P2",
            "impl Pane {\n    const GAP: f32 = 7.0;\n    fn f() -> Div { div().gap(px(Self::GAP)) }\n}",
        ),
        (
            "P2",
            "static WIDTH: f32 = 240.0;\nfn f() -> Div { div().w(px(WIDTH)) }",
        ),
        ("P3", "fn f() -> Rgba { rgb(0x112233) }"),
        ("P3", "fn f() -> Hsla { hsla(0.5, 0.2, 0.3, 1.0) }"),
        (
            "P3",
            "fn f() -> Rgba { Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } }",
        ),
        (
            "P2",
            "const BLACK: u32 = 0x000000;\nfn f() -> Rgba { rgb(BLACK) }",
        ),
        (
            "P2",
            "const CLEAR: u32 = 0;\nfn f() -> Rgba { rgba(CLEAR) }",
        ),
        (
            "P1",
            "fn f() -> Pixels { px('a: { break 'a [14.0, 12.0][0]; }) }",
        ),
        (
            "P3",
            "fn f() -> Option<Rgba> { Some(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }",
        ),
        (
            "P3",
            "fn f() -> (Hsla, u8) { (Hsla { h: 0.1, s: 0.2, l: 0.3, a: 1.0 }, 2) }",
        ),
        (
            "P3",
            "fn f(n: u8, palette: &ThemePalette) -> Rgba { match n { 1 => Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, _ => palette.bg } }",
        ),
        (
            "P3",
            "fn f(n: u8, palette: &ThemePalette) -> (Rgba, u8) { match n { 1 => (Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, 2), _ => (palette.bg, 0) } }",
        ),
        (
            "P3",
            "fn f() -> Vec<Rgba> { vec![Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }] }",
        ),
        (
            "P3",
            "fn f(palette: &ThemePalette) -> Theme { Theme { accent: Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, bg: palette.bg } }",
        ),
        (
            "P3",
            "fn f(n: u8, palette: &ThemePalette) -> Theme { match n { 1 => Theme { accent: Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, bg: palette.bg }, _ => palette.theme } }",
        ),
        (
            "P3",
            "fn f(x: bool) -> bool { is_dark(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) || x }",
        ),
        (
            "P3",
            "fn f(c: Rgba, other: bool) -> bool { c == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } || other }",
        ),
        (
            "P3",
            "fn f(n: u8, c: bool) { match n { 1 => paint(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }), _ => {} } if c {} }",
        ),
        (
            "P3",
            "fn f(map: &mut Map) { map[Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }] = 1; }",
        ),
        (
            "P3",
            "fn f(t: &mut Table) { t[idx(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })] = 1; }",
        ),
        (
            "P3",
            "fn f() { *slot_mut(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) = 1; }",
        ),
        (
            "P3",
            "fn f(c: Rgba) -> u8 { match c { x if x == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } => 1, _ => 0 } }",
        ),
        (
            "P3",
            "fn f(c: Rgba) -> u8 { match c { x if ok(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) => 1, _ => 0 } }",
        ),
        (
            "P3",
            "fn f(n: u8, mut c: Rgba, d: bool) { match n { 1 => c = Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, _ => {} } if d {} }",
        ),
        (
            "P3",
            "fn f(y: u8) { foo(|x| Rgba { r: x, g: 0.0, b: 0.0, a: 1.0 }, y) }",
        ),
        (
            "P3",
            "fn f() -> bool { check(0, Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } || false) }",
        ),
        (
            "P3",
            "fn f(c: Rgba, flag: bool) -> u8 { match c { x if flag || Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } => 1, _ => 0 } }",
        ),
        (
            "P3",
            "fn f(c: Rgba) -> u8 { match c { paint(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) => 1, _ => 0 } }",
        ),
        (
            "P3",
            "fn f(c: Rgba, a: bool) -> u8 { match c { x if if a { false } else { Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } } => 1, _ => 0 } }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } == x }",
        ),
        (
            "P3",
            "fn f(n: u8, d: Rgba) -> Rgba { match n { | 1 => Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, _ => d } }",
        ),
        (
            "P3",
            "fn f(n: u8) -> Option<Rgba> { match n { | 1 => Some(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }), _ => None } }",
        ),
        (
            "P3",
            "fn f(n: u8, d: Rgba) -> Rgba { match n { | 1 => Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, 2 | 3 => d, _ => d } }",
        ),
        (
            "P3",
            "fn f(m: &mut Map, y: u8) { (m[Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }], y) = (1, 2); }",
        ),
        (
            "P3",
            "fn f(m: &mut Map) { [m[Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }]] = [1]; }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { matches!(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, x) }",
        ),
        (
            "P3",
            "fn f() -> Rgba { Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } if_dark }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { matches!(x, _ if x == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }",
        ),
        (
            "P3",
            "fn f(x: Option<Rgba>) -> bool { matches!(x, Some(y) if y == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { matches!(x, _ if Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } == x) }",
        ),
        (
            "P3",
            "fn f(x: Rgba) { assert!(matches!(x, _ if x == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })) }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { matches!(x, y if true || Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } == y) }",
        ),
        (
            "P3",
            "fn f(x: Rgba) -> bool { matches!(x, _ if [Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }][0] == x) }",
        ),
        (
            "P3",
            "fn f(c: Rgba) -> bool { matches!(c, x if Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }.a > x.a) }",
        ),
        (
            "P3",
            "fn f(c: Rgba) -> u8 { match c { x[0] Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } => 1 } }",
        ),
        (
            "P3",
            "fn f() { for (Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, i) inside {} }",
        ),
        (
            "P2",
            "const BG: u32 = if MODE == 0x112233 { theme::A } else { theme::B };\nfn f() -> Rgba { rgb(BG) }",
        ),
        (
            "P2",
            "const BLACK: u32 = 0x000000;\nfn f(c: u32, palette: &ThemePalette) -> Rgba { rgb(if c == BLACK { palette.a } else { palette.b }) }",
        ),
        ("P4", "fn f() -> Div { div().p_2() }"),
        ("P4", "fn f() -> Div { div().px_3p5() }"),
        ("P4", "fn f() -> Div { div().pt_0p5() }"),
        ("P4", "fn f() -> Div { div().gap_1() }"),
        ("P4", "fn f() -> Div { div().gap_x_2() }"),
        ("P4", "fn f() -> Div { div().w_64() }"),
        ("P4", "fn f() -> Div { div().w_px() }"),
        ("P4", "fn f() -> Div { div().size_4() }"),
        ("P4", "fn f() -> Div { div().min_w_4() }"),
        ("P4", "fn f() -> Div { div().max_h_96() }"),
        ("P4", "fn f() -> Div { div().top_1() }"),
        ("P4", "fn f() -> Div { div().inset_2() }"),
        ("P4", "fn f() -> Div { div().m_neg_1() }"),
        ("P4", "fn f() -> Div { div().text_xs() }"),
        ("P4", "fn f() -> Div { div().text_3xl() }"),
        ("P4", "fn f() -> Div { div().rounded_md() }"),
        ("P4", "fn f() -> Div { div().rounded_xs() }"),
        ("P4", "fn f() -> Div { div().rounded_tl_lg() }"),
        ("P4", "fn f() -> Div { div().border_2() }"),
        ("P4", "fn f() -> Div { div().border_t_4() }"),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with(pattern)),
            "expected {pattern} {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_allows_tokens_variables_and_closed_exceptions() {
    for body in [
        "fn f() -> Div { div().p(px(0.0)).m(px(0.)).w(px(0)) }",
        "fn f() -> Div { div().p_0().m_0().gap_0().border_0().min_w_0() }",
        "fn f() -> Div { div().w_full().h_auto().w_1_2().h_2_3().size_full().ml_auto() }",
        "fn f() -> Div { div().flex_1().rounded_full().rounded_none() }",
        "fn f() -> Div { div().border_1().border_b_1().border_t_1().border_x_1().border_y_1() }",
        "fn f() -> Div { div().p(px(space::S2U)).gap(px(space::S3U)).rounded(px(radius::MD)) }",
        "fn f() -> Div { div().text_size(px(type_scale::UI)).line_height(relative(1.4)) }",
        "fn f(w: Pixels, h: f32) -> Div { div().w(w).h(px(h)).opacity(self.alpha) }",
        "fn f() -> Div { div().text_color(palette.fg).text_ellipsis().text_center() }",
        "fn f() -> Duration { Duration::from_millis(200) }",
        "const MAX_ITEMS: usize = 24;\nfn f(v: Vec<u8>) -> usize { v.into_iter().take(MAX_ITEMS).count() }",
        "fn f() -> &'static str { \"px(13.0) and .p_2()\" }",
        "fn f(pair: (f32, f32)) -> Pixels { px(pair.1) }",
        "fn character_index_for_point(&self, at: Point<Pixels>) -> usize { 3 }",
        "fn size(buf: [u8; 4]) -> usize { buf.len() }",
        "fn f(palette: &ThemePalette) -> Hsla { rgb(palette.bg).into() }",
        "pub fn header_bg(self, palette: &ThemePalette) -> Rgba {\n    palette.tint_bg(palette.accent)\n}",
        "#[cfg(test)]\nmod tests {\n    fn probe() -> Pixels { px(13.0) }\n}",
        "fn palette() -> &'static theme::ThemePalette { &theme::DARK_PALETTE }\nconst LIMIT: usize = 10;\nfn f() -> Div { div().p(px(theme::space::S2U)) }",
        "fn f<const N: usize>() -> usize { N }\nconst LIMIT: usize = 10;\nfn g() -> Div { div().p(px(theme::space::S2U)) }",
        "trait Limits { const MAX: usize; }\nconst LIMIT: usize = 10;\nfn g() -> Div { div().p(px(theme::space::S2U)) }",
        "struct Grid<const COLS: usize = 3> { cells: [f32; COLS] }\nconst LIMIT: usize = 10;\nfn g(cols: f32) -> Div { div().w(px(cols * space::S2U)).h(px(COLS)) }",
        "const MD: usize = 2;\nfn f() -> Div { div().rounded(px(radius::MD)) }",
        "const MAX_WIDTH: usize = 80;\nfn f(layout: &Layout) -> Div { div().max_w(px(dim::MAX_WIDTH)).w(px(layout.MAX_WIDTH)) }",
        "fn f(level: u8) -> Div { div().text_size(match level { 1 => px(type_scale::H1), _ => px(type_scale::BODY) }) }",
        "fn f(cols: usize) -> Div { div().px(if cols > 1 { px(space::S4U) } else { px(space::S2U) }) }",
        "fn f(n: usize) -> Div { div().opacity(if n >= 2 && 3 < n && n <= 4 && n != 5 && n == 6 { theme::FADED } else { theme::SOLID }) }",
        "fn f() -> Pixels { px((0..3).map(|_| space::S1U).sum::<f32>()) }",
        "const _: () = assert!(LIMIT >= 4);\nfn f() -> Pixels { px((0..3).map(|_| space::S1U).sum::<f32>()) }",
        "fn f(widths: &[f32]) -> Div { div().w(px(widths[1])) }",
        "fn f(image: &RenderImage) -> Size<DevicePixels> { image.size(1) }",
        "fn f(image: &RenderImage) -> Size<DevicePixels> { RenderImage::size(image, 1) }",
        "pub fn bg() -> gpui::Rgba {\n    palette().bg\n}",
        "impl From<Token> for Rgba {\n    fn from(t: Token) -> Self { t.rgba }\n}",
        "fn f() -> Div { div().p(px(0e-5)).m(px(0.0e+2)) }",
        "fn f(palette: &ThemePalette) -> f32 { let Rgba { r, g, b, a } = palette.tint_bg(palette.accent); r + g + b + a }",
        "fn f(bg: Hsla) -> f32 { if let Hsla { h, s, l, a } = bg { h } else { s } }",
        "fn f(c: Rgba) -> f32 { match c { Rgba { a, .. } => a } }",
        "fn f(Rgba { r, .. }: Rgba) -> f32 { r }",
        "const MIN_COLS: usize = 2;\nfn f(cols: usize) -> Div { div().px(if cols > MIN_COLS { px(space::S4U) } else { px(space::S2U) }) }",
        "const _: () = assert!(LIMIT >= 4);\nfn f(level: u8) -> Div { div().text_size(match level { 1 => px(type_scale::H1), _ => px(type_scale::BODY) }) }",
        "fn f(swatch: &Swatch) -> u32 { swatch.rgba(255) }",
        "fn f(base: *const u8) -> Div { let raw: *const ui::Raw = base.add(4); div().p(px(ui::space::S2U)) }",
        "trait Limits {\n    const MAX: usize;\n    const LIMIT: usize = 10;\n    fn w() -> Div { div().w(px(Self::MAX)) }\n}",
        "fn f(n: u32, palette: &ThemePalette) -> Rgba { rgb(if n > 0 { palette.a } else { palette.b }) }",
        "fn f(tier: u8, palette: &ThemePalette) -> Rgba { rgb(match tier { 1 => palette.accent, _ => palette.s2 }) }",
        "fn f(n: u8, palette: &ThemePalette) -> Rgba { rgb(match n { 0..3 => palette.a, _ => palette.b }) }",
        "const MAX_RETRIES: usize = 3;\nfn f(retries: usize, palette: &ThemePalette) -> Rgba { rgb(if retries >= MAX_RETRIES { palette.failed } else { palette.fg }) }",
        "const HEADER_LEN: usize = 16;\nfn size(buf: [u8; HEADER_LEN]) -> usize { buf.len() }",
        "fn size(buf: [u8; 4 * 4]) -> usize { buf.len() }",
        "fn rgba(buf: [u8; 2 * 2]) -> Rgba { Rgba::from(buf) }",
        "pub(crate) fn px(values: [f32; 2 * 2]) -> Pixels { Pixels::default() }",
        "fn f(opt_color: Option<Rgba>) -> f32 { if let Some(Rgba { r, g, b, a }) = opt_color { r + g + b + a } else { 0.0 } }",
        "fn f(pair: (Hsla, u8)) -> f32 { let (Hsla { h, s, l, a }, _) = pair; h + s + l + a }",
        "fn f(c: Rgba) -> f32 { match c { Rgba { a, .. } if a > 0.5 => a, _ => 0.0 } }",
        "fn f(c: Option<Rgba>) -> f32 { match c { Some(Rgba { a, .. }) if a > 0.5 => a, _ => 0.0 } }",
        "fn f(colors: &[(Rgba, u8)]) -> f32 { colors.iter().map(|(Rgba { r, .. }, _)| r).sum() }",
        "fn f([Hsla { h, .. }, _]: [Hsla; 2]) -> f32 { h }",
        "const NONE: f32 = 0.0;\nfn f() -> Div { div().p(px(NONE)) }",
        "fn f(nested: Option<Option<Rgba>>) -> f32 { if let Some(Some(Rgba { a, .. })) = nested { a } else { 0.0 } }",
        "const ACCENT: u32 = theme::ACCENT_HEX;\nfn f() -> Rgba { rgb(ACCENT) }",
        "fn f(theme: Theme) -> f32 { let Theme { accent: Rgba { r, .. }, .. } = theme; r }",
        "fn f(t: Theme) -> f32 { let Theme { accent: Rgba { r, .. } } = t; r }",
        "fn f(t: Option<Theme>) -> f32 { if let Some(Theme { accent: Rgba { r, .. }, .. }) = t { r } else { 0.0 } }",
        "fn f(apply: impl Fn()) -> f32 { apply(|Rgba { r, .. }, _| r) }",
        "fn f(apply: impl Fn()) -> f32 { apply(move |Rgba { r, .. }, _| r) }",
        "fn f(a: u8, zip: impl Fn()) -> f32 { zip(a, |Rgba { r, .. }, _| r) }",
        "fn f() -> f32 { let g = |Rgba { r, .. }, _: u8| r; 0.0 }",
        "fn f() -> f32 { let g = |Rgba { r, .. }: Rgba| r; 0.0 }",
        "fn f() -> f32 { |Rgba { r, .. }, _: u8| r; 0.0 }",
        "fn f() -> f32 { let a = 1; |Rgba { r, .. }, _: u8| r; 0.0 }",
        "fn f(colors: Vec<Rgba>) { for Rgba { r, .. } in colors {} }",
        "fn f(colors: Vec<(Rgba, u8)>) { for (Rgba { r, .. }, i) in colors {} }",
        "fn f(c: &Rgba) -> f32 { let &Rgba { r, .. } = c; r }",
        "fn f(c: &mut Rgba) -> f32 { let &mut Rgba { r, .. } = c; r }",
        "fn f(n: u32, palette: &ThemePalette) -> Rgba { rgb(if n > 255 { palette.a } else { palette.b }) }",
        "const BG: u32 = theme::COLORS[0];\nfn f() -> Rgba { rgb(BG) }",
        "const BG: u32 = if LEVEL > 0 { theme::A } else { theme::B };\nfn f() -> Rgba { rgb(BG) }",
        "const W: f32 = theme::WIDTHS[2];\nfn f() -> Pixels { px(W) }",
        "const STEPS: [f32; 4] = [space::S1U; 4];\nfn f() -> Pixels { px(STEPS[1]) }",
        "const W: f32 = if LEVEL > 2 { space::S2U } else { space::S3U };\nfn f() -> Pixels { px(W) }",
        "fn f(a: u8, Rgba { r, .. }: Rgba) -> f32 { r }",
        "fn f(c: Rgba) -> f32 { let Rgba { r, .. }: Rgba = c; r }",
        "fn f(c: Rgba) -> f32 { match c { _ if false => 0.0, Rgba { a, .. } => a } }",
        "fn f(c: Rgba) -> f32 { match c { _ if false => {} Rgba { a, .. } => a } }",
        "fn f(c: Option<Rgba>) -> f32 { match c { None | Some(Rgba { a, .. }) => a } }",
        "fn f(c: Rgba) -> f32 { match c { Rgba { a, .. } | Rgba { r: a, .. } => a } }",
        "fn f(c: Rgba) -> f32 { match c { c @ Rgba { a, .. } => a } }",
        "fn f() -> f32 { let g = |Rgba { r, .. }| r; 0.0 }",
        "fn f(c: Option<Rgba>) -> f32 { if let Option::Some(Rgba { a, .. }) = c { a } else { 0.0 } }",
        "fn f(c: gpui::Rgba) -> f32 { let gpui::Rgba { r, .. } = c; r }",
        "fn f(c: Rgba) -> f32 { let r; Rgba { r, .. } = c; r }",
        "fn f(p: (u8, Theme)) -> f32 { let (_, Theme { accent: Rgba { r, .. } }) = p; r }",
        "fn f(t: Theme) -> f32 { match t { Theme { accent: Rgba { r, .. } } => r } }",
        "fn f(t: Theme) -> f32 { match t { _ if false => {} Theme { accent: Rgba { r, .. } } => r } }",
        "fn f(t: Theme) -> f32 { match t { t @ Theme { accent: Rgba { r, .. } } => r } }",
        "fn f() -> f32 { let g = |Theme { accent: Rgba { r, .. } }| r; 0.0 }",
        "fn f(t: &Theme) -> f32 { let &Theme { accent: Rgba { r, .. } } = t; r }",
        "fn f(&&Theme { accent: Rgba { r, .. } }: &&Theme) -> f32 { r }",
        "const _: () = assert!(LIMIT >= 2 * 3 + 1);\nfn f() -> Pixels { px((0..3).map(|_| space::S1U).sum::<f32>()) }",
        "fn f() -> impl Fn(Rgba, u8) -> f32 { return |Rgba { r, .. }, _| r; }",
        "fn f(n: u8, g: Handler) -> Handler { match n { 0 => |Rgba { r, .. }, _| r, _ => g } }",
        "fn f() { let fs = [|Rgba { r, .. }, _: u8| r]; }",
        "fn f() -> Handler { Handler { on_color: |Rgba { r, .. }, _: u8| r } }",
        "fn f(o: Outer) -> f32 { let Outer { theme: Theme { accent: Rgba { r, .. } } } = o; r }",
        "fn f(ts: Vec<Theme>) { for Theme { accent: Rgba { r, .. } } in ts {} }",
        "fn f(ts: [Theme; 1]) -> f32 { let [Theme { accent: Rgba { r, .. } }] = ts; r }",
        "fn f(t: Theme) -> f32 { let r; Theme { accent: Rgba { r, .. } } = t; r }",
        "fn f(c: Option<Rgba>) -> f32 { match c { Some(Rgba { a, .. } | Rgba { r: a, .. }) => a, None => 0.0 } }",
        "fn f(c: Rgba) -> f32 { if let Rgba { a, .. } | Rgba { r: a, .. } = c { a } else { 0.0 } }",
        "fn f(c: [Rgba; 1]) -> f32 { let [Rgba { r, .. } | Rgba { g: r, .. }] = c; r }",
        "fn f(cs: Vec<Option<Rgba>>) { for Some(Rgba { r, .. }) | None in cs {} }",
        "fn f(c: Rgba) -> bool { matches!(c, Rgba { a, .. }) }",
        "fn f(c: Option<Rgba>) -> bool { matches!(c, Some(Rgba { .. })) }",
        "fn f(c: Rgba) { assert!(matches!(c, Rgba { .. })) }",
        "fn f(c: Rgba) -> bool { matches!(c, Rgba { .. },) }",
        "fn f(c: Rgba) -> bool { matches!(c, motif @ Rgba { .. }) }",
        "fn f(c: Rgba) -> f32 { match c { ref c @ Rgba { a, .. } => a } }",
        "fn f(c: Rgba) -> f32 { match c { #[allow(unused)] Rgba { a, .. } => a } }",
        "fn f(c: Rgba) -> f32 { match c { | Rgba { a, .. } => a } }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_names_each_design_and_color_call() {
    for (call, body) in [
        ("px", "fn f() -> Pixels { px(13.0) }"),
        ("rems", "fn f() -> Rems { rems(0.5) }"),
        ("Pixels::from", "fn f() -> Pixels { Pixels::from(24.0) }"),
        (
            "Pixels::from",
            "fn f() -> Pixels { gpui::Pixels::from(24.0) }",
        ),
        ("Rems", "fn f() -> Rems { Rems(0.5) }"),
        ("hsl", "fn f() -> Hsla { hsl(0.5, 0.2, 0.3) }"),
        (
            "px",
            "fn f(level: u8) -> Pixels { px(match level { 1 => 12.0, _ => 8.0 }) }",
        ),
        ("px", "fn f() -> Pixels { px((1 << 4) as f32) }"),
        ("px", "fn f() -> Pixels { px((32 >> 1) as f32) }"),
        (
            "px",
            "fn f(base: u32) -> Pixels { px({ let mut v = base; v <<= 3; v } as f32) }",
        ),
        (
            "px",
            "fn f(shift: u32) -> Pixels { px((1 << shift) as f32) }",
        ),
        ("px", "fn f(base: u32) -> Pixels { px((base << 4) as f32) }"),
        ("px", "fn f(base: u32) -> Pixels { px((base >> 1) as f32) }"),
        (
            "px",
            "fn f() -> Pixels { px({ let mut v = space::S4U; v >>= 2; v }) }",
        ),
        ("px", "fn f() -> Pixels { px(loop { break [14.0][0]; }) }"),
        ("px", "fn f() -> Pixels { px([{ let _ = 0; 14.0 }][0]) }"),
        (
            "px",
            "const PAD: f32 = 13.0;\nfn f() -> Div { div().p(px(self::PAD)) }",
        ),
        ("rgb", "fn f() -> Rgba { crate::util::rgb(0x334455) }"),
        ("rgb", "fn f() -> Rgba { rgb(0x112233 >> 0) }"),
        (
            "rgba",
            "fn f(alpha: u32) -> Rgba { rgba((0x112233 << 8) | alpha) }",
        ),
        (
            "rgb",
            "const ACCENT: u32 = 0x445566;\nfn f() -> Rgba { rgb(ACCENT) }",
        ),
        (
            "rgb",
            "fn f(n: u32) -> Rgba { rgb(if n > 1 { 0x112233 } else { 0x445566 }) }",
        ),
        (
            "text_size",
            "fn f() -> Div { div().text_size(px(space::S2U) * 2.0) }",
        ),
        (
            "line_height",
            "fn f(h: f32) -> Div { div().line_height(px(h) * 1.5) }",
        ),
        ("opacity", "fn f() -> Div { div().opacity(0.45) }"),
        ("size", "fn f() -> Size<f32> { size(12.0, 18.0) }"),
        ("size", "fn f(w: Pixels) -> Div { div().size(w * 2.0) }"),
        ("point", "fn f() -> Point<f32> { gpui::point(2.0, 3.0) }"),
        ("rgb", "fn f() -> Rgba { rgb(\n    0x112233,\n) }"),
        (
            "rgb",
            "fn f(on: bool, palette: &ThemePalette) -> Rgba { rgb(if on { 0x112233 } else { palette.fg }) }",
        ),
        ("rgba", "fn f() -> Rgba { gpui::rgba(0x11223344) }"),
        (
            "hsla",
            "fn f(hue: f32) -> Hsla { hsla(hue, 0.5, 0.4, 1.0) }",
        ),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        let needle = format!("inside `{call}(...)`");
        assert!(
            found.iter().any(|v| v.message.contains(&needle)),
            "expected {needle} for {body:?}, got {found:?}"
        );
    }

    for body in [
        "fn f() -> Rgba {\n    Rgba\n    { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }\n}",
        "fn f() -> Hsla { Hsla { h: 0.1, s: 0.2, l: 0.3, a: 1.0 } }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found
                .iter()
                .any(|v| v.message.starts_with("P3 raw color struct literal")),
            "expected P3 struct literal for {body:?}, got {found:?}"
        );
    }

    let colors = direct_design_values(GPUI_PANE, "fn f() -> Hsla { hsla(0.5, 0.2, 0.3, 1.0) }");
    assert_eq!(colors.len(), 1, "one finding per color call: {colors:?}");

    for (literal, body) in [
        (
            "0x112233",
            "fn f(n: u32) -> Rgba { rgb(if n > 1 { 0x112233 } else { 0x445566 }) }",
        ),
        (
            "0x445566",
            "fn f(tier: u8, palette: &ThemePalette) -> Rgba { rgb(match tier { 1 => 0x445566, _ => palette.s2 }) }",
        ),
        (
            "0x778899",
            "fn f(n: u32) -> Rgba { rgb(if n == 2 || n < 3 { 0x778899 } else { 0x112233 }) }",
        ),
        (
            "0x112233",
            "fn f() -> Rgba { rgb((0x112233..0x112234).start) }",
        ),
        (
            "0x112233",
            "fn f(v: u32, palette: &ThemePalette) -> Rgba { rgb(match v { c @ 0x112233 => c, _ => palette.bg }) }",
        ),
        (
            "0x112233",
            "fn f(x: u32, palette: &ThemePalette) -> Rgba { rgb(if x == 0x112233 { x } else { palette.fg }) }",
        ),
        (
            "0x112233",
            "fn f() -> Rgba { rgb(const_hex::<0x112233>()) }",
        ),
        (
            "0x112233",
            "fn f(c: u32) -> Rgba { rgb(match c { 0x112233 => c, _ => c }) }",
        ),
        (
            "256",
            "fn f(n: u32, palette: &ThemePalette) -> Rgba { rgb(if n > 256 { palette.a } else { palette.b }) }",
        ),
        (
            "2f32",
            "fn f(t: f32, palette: &ThemePalette) -> Rgba { rgb(if t > 2f32 { palette.a } else { palette.b }) }",
        ),
        (
            "0.2",
            "const A: f32 = 1.0;\nfn f(h: f32) -> Hsla { hsla(h, 0.2, 0.3, A) }",
        ),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert_eq!(found.len(), 1, "one finding per color call: {found:?}");
        assert!(
            found[0].message.contains(&format!("`{literal}`")),
            "expected the color literal {literal} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_semantic_tokens_reference_scales_only() {
    let tokens = "experiments/desk-gpui/crates/desk-gpui/src/design_tokens.rs";
    for body in [
        "pub mod surface {\n    pub const COMPOSER: Inset = Inset { x: 14.0, top: 12.0, bottom: 12.0 };\n}",
        "pub mod stack {\n    pub const GAP: f32 = 13.0;\n}",
        "pub mod stack {\n    pub const GAP: usize = 1 << 4;\n}",
        "pub mod surface {\n    pub fn row_insets(compact: bool) -> [f32; 2] { if compact { return [14.0, 12.0]; } [space::S4U, space::S3U] }\n}",
        "pub mod surface {\n    pub fn row_insets() -> [f32; 2] { 'a: { break 'a [14.0, 12.0]; } }\n}",
    ] {
        let found = direct_design_values(tokens, body);
        assert!(
            found
                .iter()
                .any(|v| v.message.starts_with("P2 numeric literal")),
            "expected P2 for semantic token literal in {body:?}, got {found:?}"
        );
    }
    for body in [
        "pub mod scale {\n    pub const STEPS: [f32; 4] = [space::S1U, space::S2U, space::S3U, space::S4U];\n}",
        "pub mod dim { pub fn panel_max() -> Pixels { px(180.0) } }",
        "pub mod stack {\n    pub const NONE: f32 = 0.0;\n}",
    ] {
        let found = direct_design_values(tokens, body);
        assert!(
            found.is_empty(),
            "expected no finding for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_target_paths_and_dim_module() {
    let raw = "fn f() -> Div { div().p(px(13.0)).p_2().text_xs() }";
    for path in [
        "experiments/desk-gpui/crates/desk-gpui/src/theme.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/ui_components/buttons.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/gallery/runner.rs",
        "experiments/desk-gpui/crates/desk-gpui/tests/ui_layout_audit.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/chat_transport_tests.rs",
        "experiments/desk-gpui/crates/desk-protocol/src/lib.rs",
        "server-rs/crates/af-desk-server/src/lib.rs",
    ] {
        let found = direct_design_values(path, raw);
        assert!(
            found.is_empty(),
            "expected {path} outside {DIRECT_DESIGN_VALUE}, got {found:?}"
        );
    }

    for path in [
        GPUI_PANE,
        "experiments/desk-gpui/crates/desk-gpui/src/main.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/add_bot_modal/mod.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/features/qa/pane.rs",
    ] {
        assert_eq!(
            direct_design_values(path, raw).len(),
            3,
            "expected P1 and two P4 findings for {path}"
        );
    }

    let tokens = "experiments/desk-gpui/crates/desk-gpui/src/design_tokens.rs";
    let dim_only = "pub mod dim {\n    pub const UNSENT_PANEL_MAX_H: f32 = 180.0;\n    pub fn panel_max() -> Pixels { px(180.0) }\n}\npub mod surface {\n    pub const COMPOSER: Inset = Inset { x: space::S3_5U, top: space::S3U, bottom: space::S3U };\n}";
    let found = direct_design_values(tokens, dim_only);
    assert!(
        found.is_empty(),
        "dim module must allow literals: {found:?}"
    );

    let outside_dim =
        "pub mod dim {\n    pub const ROW_H: f32 = 28.0;\n}\npub fn row() -> Pixels { px(28.0) }";
    let found = direct_design_values(tokens, outside_dim);
    assert_eq!(
        found.len(),
        1,
        "literal outside dim must be flagged: {found:?}"
    );
    assert_eq!(found[0].line, 4);
}

#[test]
fn gpui_multicrate_design_value_and_ssot_boundaries() {
    let raw = "fn f() -> Div { div().bg(rgb(0x112233)).p(px(13.0)).p_2().text_xs() }";

    for path in [
        "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs",
        "experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs",
        "experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs",
    ] {
        assert!(
            direct_design_values(path, raw).is_empty(),
            "expected {path} to be SSOT-exempt"
        );
        let diff = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,1 @@\n+{raw}\n"
        );
        assert!(
            !has_rule(&lint_diff_text(&diff, false), "ADR-0008-DESIGN-SYSTEM-SSOT"),
            "expected {path} to be SSOT-exempt from ADR-0008-DESIGN-SYSTEM-SSOT"
        );
    }

    for path in [
        "experiments/desk-gpui/crates/desk-pane-chat/src/view.rs",
        "experiments/desk-gpui/crates/desk-pane-chat/src/theme.rs",
        "experiments/desk-gpui/crates/desk-pane-bots/src/theme.rs",
        "experiments/desk-gpui/crates/desk-pane-ops/src/generated_tokens.rs",
        "experiments/desk-gpui/crates/desk-ui-kit/src/nested/theme.rs",
    ] {
        let found = direct_design_values(path, raw);
        assert_eq!(
            found.len(),
            4,
            "expected P1/P3/P4 findings for {path}, got {found:?}"
        );
        let diff = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,1 @@\n+{raw}\n"
        );
        assert!(
            has_rule(&lint_diff_text(&diff, false), "ADR-0008-DESIGN-SYSTEM-SSOT"),
            "expected ADR-0008-DESIGN-SYSTEM-SSOT for {path}"
        );
    }

    let ui_kit_tokens = "experiments/desk-gpui/crates/desk-ui-kit/src/design_tokens.rs";
    let dim_only = "pub mod dim {\n    pub fn panel_max() -> Pixels { px(180.0) }\n}\n";
    assert!(
        direct_design_values(ui_kit_tokens, dim_only).is_empty(),
        "desk-ui-kit design_tokens.rs dim module must remain exempt"
    );

    let pane_tokens = "experiments/desk-gpui/crates/desk-pane-chat/src/design_tokens.rs";
    let found = direct_design_values(pane_tokens, dim_only);
    assert!(
        !found.is_empty(),
        "pane crate design_tokens.rs must not bypass via dim module"
    );
}

#[test]
fn gpui_vertical_crush_and_external_refs_cover_multicrate_and_block_backend_bypass() {
    let crush_body = "pub fn row() { let _ = div().flex().child(div().min_w_0().child(\"t\")).child(div().flex_shrink_0()); }";
    for path in [
        "experiments/desk-gpui/crates/desk-ui-kit/src/card.rs",
        "experiments/desk-gpui/crates/desk-pane-chat/src/card.rs",
        "experiments/desk-gpui/crates/desk-pane-chat/src/backend.rs",
    ] {
        let diff = make_added_file_diff(path, crush_body);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "ADR-0001-GPUI-VERTICAL-CRUSH"
            ),
            "expected ADR-0001-GPUI-VERTICAL-CRUSH for {path}"
        );
    }
    let proto_crush = make_added_file_diff(
        "experiments/desk-gpui/crates/desk-protocol/src/card.rs",
        crush_body,
    );
    assert!(!has_rule(
        &lint_diff_text(&proto_crush, false),
        "ADR-0001-GPUI-VERTICAL-CRUSH"
    ));

    let ext_ref_body = "pub fn label() -> &'static str { \"CodeDen\" }";
    for path in [
        "experiments/desk-gpui/crates/desk-ui-kit/src/view.rs",
        "experiments/desk-gpui/crates/desk-pane-chat/src/view.rs",
        "experiments/desk-gpui/crates/desk-pane-chat/src/backend.rs",
    ] {
        let diff = make_added_file_diff(path, ext_ref_body);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "ADR-0008-NO-EXTERNAL-REF-NAMES"
            ),
            "expected ADR-0008-NO-EXTERNAL-REF-NAMES for {path}"
        );
    }
    for exempt in [
        "experiments/desk-gpui/crates/desk-protocol/src/lib.rs",
        "experiments/desk-gpui/crates/desk-gpui/src/backend.rs",
    ] {
        let diff = make_added_file_diff(exempt, ext_ref_body);
        assert!(
            !has_rule(
                &lint_diff_text(&diff, false),
                "ADR-0008-NO-EXTERNAL-REF-NAMES"
            ),
            "expected {exempt} exempt from ADR-0008-NO-EXTERNAL-REF-NAMES"
        );
    }
}

fn gpui_pane_diff(added_body: &str) -> String {
    format!(
        "diff --git a/{GPUI_PANE} b/{GPUI_PANE}\n--- a/{GPUI_PANE}\n+++ b/{GPUI_PANE}\n@@ -1,3 +1,6 @@\n fn legacy() -> Div {{\n     div().p(px(12.0)).gap_1()\n }}\n+fn fresh() -> Div {{\n+    {added_body}\n+}}\n"
    )
}

fn gpui_pane_file(added_body: &str) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        GPUI_PANE.to_string(),
        format!(
            "fn legacy() -> Div {{\n    div().p(px(12.0)).gap_1()\n}}\nfn fresh() -> Div {{\n    {added_body}\n}}\n"
        ),
    );
    files
}

#[test]
fn gpui_direct_design_value_checks_added_lines_only() {
    let clean = "div().p(px(space::S2U))";
    let found: Vec<Violation> =
        lint_diff_text_with_files(&gpui_pane_diff(clean), &gpui_pane_file(clean), false)
            .into_iter()
            .filter(|v| v.rule == DIRECT_DESIGN_VALUE)
            .collect();
    assert!(
        found.is_empty(),
        "untouched legacy lines must not fail: {found:?}"
    );

    let raw = "div().p(px(13.0))";
    let found: Vec<Violation> =
        lint_diff_text_with_files(&gpui_pane_diff(raw), &gpui_pane_file(raw), false)
            .into_iter()
            .filter(|v| v.rule == DIRECT_DESIGN_VALUE)
            .collect();
    assert_eq!(
        found.len(),
        1,
        "only the added raw value must fail: {found:?}"
    );
    assert_eq!(found[0].line, 5);
}

fn direct_design_values_for_edit(
    old_line: &str,
    new_line: &str,
    edited_line: usize,
    new_file: &str,
) -> Vec<Violation> {
    let lines: Vec<&str> = new_file.lines().collect();
    let mut diff = format!(
        "diff --git a/{GPUI_PANE} b/{GPUI_PANE}\n--- a/{GPUI_PANE}\n+++ b/{GPUI_PANE}\n@@ -1,{n} +1,{n} @@\n",
        n = lines.len()
    );
    for (idx, line) in lines.iter().enumerate() {
        if idx + 1 == edited_line {
            assert_eq!(*line, new_line);
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    let mut files = BTreeMap::new();
    files.insert(GPUI_PANE.to_string(), new_file.to_string());
    lint_diff_text_with_files(&diff, &files, false)
        .into_iter()
        .filter(|v| v.rule == DIRECT_DESIGN_VALUE)
        .collect()
}

#[test]
fn gpui_direct_design_value_triggers_on_call_and_definition_lines() {
    let opening_only = direct_design_values_for_edit(
        "    div().h(px(",
        "    div().w(px(",
        2,
        "fn f() -> Div {\n    div().w(px(\n        240.0,\n    ))\n}\n",
    );
    assert_eq!(opening_only.len(), 1, "{opening_only:?}");
    assert_eq!(opening_only[0].line, 3);
    assert!(opening_only[0].message.starts_with("P1"));

    let definition_only = direct_design_values_for_edit(
        "const PAD: f32 = space::S3U;",
        "const PAD: f32 = 13.0;",
        1,
        "const PAD: f32 = 13.0;\nfn f() -> Div {\n    div().p(px(PAD))\n}\n",
    );
    assert_eq!(definition_only.len(), 1, "{definition_only:?}");
    assert_eq!(definition_only[0].line, 3);
    assert!(definition_only[0].message.starts_with("P2"));

    let earlier_duplicate = direct_design_values_for_edit(
        "impl A { const PAD: f32 = space::S3U; }",
        "impl A { const PAD: f32 = 13.0; }",
        1,
        "impl A { const PAD: f32 = 13.0; }\nimpl B {\n    const PAD: f32 = 14.0;\n    fn f() -> Div { div().p(px(Self::PAD)) }\n}\n",
    );
    assert_eq!(earlier_duplicate.len(), 1, "{earlier_duplicate:?}");
    assert_eq!(earlier_duplicate[0].line, 4);

    let opening_color = direct_design_values_for_edit(
        "    rgba(",
        "    rgb(",
        2,
        "fn f() -> Rgba {\n    rgb(\n        0x112233,\n    )\n}\n",
    );
    assert_eq!(opening_color.len(), 1, "{opening_color:?}");
    assert!(opening_color[0].message.starts_with("P3"));

    let second_color_literal = direct_design_values_for_edit(
        "        palette.fg",
        "        0x445566",
        5,
        "fn f(active: bool, palette: &ThemePalette) -> Rgba {\n    rgb(if active {\n        0x112233\n    } else {\n        0x445566\n    })\n}\n",
    );
    assert_eq!(second_color_literal.len(), 1, "{second_color_literal:?}");
    assert_eq!(second_color_literal[0].line, 5);
    assert!(second_color_literal[0].message.contains("`0x445566`"));

    let opening_const_call = direct_design_values_for_edit(
        "    div().p(rems(",
        "    div().p(px(",
        3,
        "const PAD: f32 = 13.0;\nfn f() -> Div {\n    div().p(px(\n        PAD,\n    ))\n}\n",
    );
    assert_eq!(opening_const_call.len(), 1, "{opening_const_call:?}");
    assert_eq!(opening_const_call[0].line, 4);
    assert!(opening_const_call[0].message.starts_with("P2"));

    let initializer_only = direct_design_values_for_edit(
        "    space::S3U;",
        "    13.0;",
        2,
        "const PAD: f32 =\n    13.0;\nfn f() -> Div {\n    div().p(px(PAD))\n}\n",
    );
    assert_eq!(initializer_only.len(), 1, "{initializer_only:?}");
    assert_eq!(initializer_only[0].line, 4);
    assert!(initializer_only[0].message.starts_with("P2"));

    let keyword_only = direct_design_values_for_edit(
        "const PAD_OLD: f32 =",
        "const PAD: f32 =",
        1,
        "const PAD: f32 =\n    13.0;\nfn f() -> Div {\n    div().p(px(PAD))\n}\n",
    );
    assert_eq!(keyword_only.len(), 1, "{keyword_only:?}");
    assert_eq!(keyword_only[0].line, 4);

    let color_initializer_only = direct_design_values_for_edit(
        "    0x112233;",
        "    0x000000;",
        2,
        "const BLACK: u32 =\n    0x000000;\nfn f() -> Rgba {\n    rgb(BLACK)\n}\n",
    );
    assert_eq!(
        color_initializer_only.len(),
        1,
        "{color_initializer_only:?}"
    );
    assert_eq!(color_initializer_only[0].line, 4);
    assert!(color_initializer_only[0].message.starts_with("P2"));

    let untouched = direct_design_values_for_edit(
        "fn f() -> Div {",
        "fn g() -> Div {",
        1,
        "fn g() -> Div {\n    div().w(px(\n        240.0,\n    ))\n}\n",
    );
    assert!(untouched.is_empty(), "{untouched:?}");
}

#[test]
fn real_git_repo_staged_gpui_panel_with_new_px_literal_fails() {
    let repo = TempDir::new("gpui-design-value");
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    let pane = "experiments/desk-gpui/crates/desk-gpui/src/reports_pane.rs";
    let legacy = "pub fn header() -> Div {\n    div().p(px(12.0)).gap_1()\n}\n";
    repo.write(pane, legacy);
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init"]);
    let root_str = repo.path().to_str().expect("utf8 path");

    repo.write(
        pane,
        &format!("{legacy}pub fn body() -> Div {{\n    div().p(px(space::S3U))\n}}\n"),
    );
    run_git_cmd(repo.path(), &["add", pane]);
    let staged_ok = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(
        staged_ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&staged_ok.stderr)
    );

    repo.write(
        pane,
        &format!("{legacy}pub fn body() -> Div {{\n    div().p(px(13.0))\n}}\n"),
    );
    run_git_cmd(repo.path(), &["add", pane]);
    let staged_fail = run_cli(&["--staged", "--repo-root", root_str], &[]);
    assert_eq!(staged_fail.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&staged_fail.stderr);
    assert!(
        stderr.contains(&format!("[{DIRECT_DESIGN_VALUE}] {pane}:5: P1")),
        "{stderr}"
    );
}

#[test]
fn gpui_direct_design_value_syn_known_gaps_closure_and_generics() {
    for allowed in [
        "fn f() -> f32 { let g = |Rgba { r, .. },| r; 0.0 }",
        "fn f(apply: impl Fn()) -> f32 { apply(|Rgba { r, .. },| r) }",
        "fn f() -> f32 { let g = |c: &dyn Iterator<Item = u8>, Rgba { r, .. }: Rgba| r; 0.0 }",
        "fn f() -> f32 { let g = |Rgba { r, .. }: Rgba, c: &dyn Iterator<Item = u8>| r; 0.0 }",
        "const PAD: Foo<Item = Bar<13>> = theme::PAD;\nfn f() -> Pixels { px(PAD) }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }

    for (pattern, body) in [
        (
            "P3",
            "fn f(y: u8) { foo(|x,| Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }, |z| z) }",
        ),
        (
            "P3",
            "fn f(palette: &ThemePalette) -> Rgba { let _ = |x,| Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }; palette.bg }",
        ),
        (
            "P2",
            "const PAD: Foo<Item = Bar> = 13.0;\nfn f() -> Pixels { px(PAD) }",
        ),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with(pattern)),
            "expected {pattern} {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_syn_known_gaps_bitor_and_field_or_pattern() {
    for allowed in [
        "fn f(t: Theme) -> f32 { let Theme { accent: Rgba { r, .. } | Rgba { g: r, .. } } = t; r }",
        "fn f(t: Theme) -> f32 { match t { Theme { accent: Rgba { r, .. } | Rgba { g: r, .. } } => r } }",
        "fn f(t: Theme) -> bool { matches!(t, Theme { accent: Rgba { r, .. } | Rgba { g: r, .. } }) }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }

    for body in [
        "fn f(other: Rgba) -> Rgba { (Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } | other) }",
        "fn f(other: Rgba) -> [Rgba; 1] { [Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } | other] }",
        "fn f(other: Rgba) -> Rgba { (other | Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with("P3")),
            "expected P3 {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_syn_macros_and_fallbacks() {
    for allowed in [
        "fn f(c: Rgba) -> bool { matches!(c, Rgba { r, .. } | Rgba { g: r, .. }) }",
        "fn f(t: Theme) { let _ = serde_json::json!({ \"k\": 1 }); let Theme { accent: Rgba { r, .. } | Rgba { g: r, .. } } = t; let _ = r; }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }

    let vec_repeat = direct_design_values(GPUI_PANE, "fn f() -> Vec<Pixels> { vec![px(13.0); 4] }");
    assert_eq!(vec_repeat.len(), 1, "{vec_repeat:?}");
    assert!(vec_repeat[0].message.contains("`13.0`"));

    for (pattern, body) in [
        (
            "P3",
            "fn f(c: Rgba) -> bool { matches!(c, Rgba { a, .. } if a > 0.5 && c == Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }",
        ),
        (
            "P3",
            "fn f() { let _ = serde_json::json!({ \"color\": Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } }); }",
        ),
        ("P1", "fn f() -> Pixels { px(custom_dsl!(@raw => 13.0)) }"),
        ("P1", "fn wip( { div().p(px(13.0)) }"),
        (
            "P3",
            "fn wip( { let _ = Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }; }",
        ),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with(pattern)),
            "expected {pattern} {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_r1_macro_repeat_delimiter_and_len() {
    for (pattern, body) in [
        (
            "P1",
            "fn f() -> Div { scoped! { init(); div().p(px(13.0)) } }",
        ),
        (
            "P3",
            "fn f() -> Rgba { scoped! { init(); Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 } } }",
        ),
        (
            "P2",
            "const PAD: f32 = scoped! { init(); 13.0 };\nfn f() -> Div { div().p(px(PAD)) }",
        ),
        (
            "P1",
            "fn f() -> Vec<u8> { vec![0; { let _ = px(13.0); 4 }] }",
        ),
        ("P1", "fn f() -> Div { scoped![init(); div().p(px(13.0))] }"),
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with(pattern)),
            "expected {pattern} {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }

    let allowed_px =
        direct_design_values(GPUI_PANE, "fn f() -> Pixels { px(vec![space::S1U; 4][0]) }");
    assert!(
        allowed_px.is_empty(),
        "expected no finding, got {allowed_px:?}"
    );

    let tokens = "experiments/desk-gpui/crates/desk-gpui/src/design_tokens.rs";
    let allowed_tokens = direct_design_values(
        tokens,
        "pub fn widths() -> Vec<f32> { vec![space::S1U; 4] }",
    );
    assert!(
        allowed_tokens.is_empty(),
        "expected no finding, got {allowed_tokens:?}"
    );
}

#[test]
fn gpui_direct_design_value_r1_macro_rules_fallback() {
    let badge = direct_design_values(
        GPUI_PANE,
        "macro_rules! badge { () => { div().p(px(13.0)).border_color(Rgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }) }; }\nfn render() -> Div { badge!() }",
    );
    assert!(
        badge.iter().any(|v| v.message.starts_with("P1")),
        "expected P1 in macro_rules!, got {badge:?}"
    );
    assert!(
        badge.iter().any(|v| v.message.starts_with("P3")),
        "expected P3 in macro_rules!, got {badge:?}"
    );

    let padded = direct_design_values(
        GPUI_PANE,
        "macro_rules! padded { () => { const PAD: f32 = 13.0; div().p(px(PAD)) }; }\nfn render() -> Div { padded!() }",
    );
    assert!(
        padded.iter().any(|v| v.message.starts_with("P2")),
        "expected P2 in macro_rules!, got {padded:?}"
    );

    let test_only = direct_design_values(
        GPUI_PANE,
        "#[cfg(test)]\nmacro_rules! test_badge { () => { div().p(px(13.0)) }; }",
    );
    assert!(
        test_only.is_empty(),
        "expected #[cfg(test)] macro_rules! exempt, got {test_only:?}"
    );
}

#[test]
fn gpui_direct_design_value_r1_negative_small_integer_patterns() {
    for allowed in [
        "fn f(delta: i32, palette: &ThemePalette) -> Rgba { rgb(match delta { -1 => palette.a, _ => palette.b }) }",
        "fn f(delta: i32, palette: &ThemePalette) -> Rgba { rgb(match delta { -1..=1 => palette.a, _ => palette.b }) }",
        "fn f(delta: i32, palette: &ThemePalette) -> Rgba { rgb(match delta { -255i32 => palette.a, _ => palette.b }) }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }

    for body in [
        "fn f(delta: i32, palette: &ThemePalette) -> Rgba { rgb(match delta { -256 => palette.a, _ => palette.b }) }",
        "fn f(delta: i32, palette: &ThemePalette) -> Rgba { rgb(match delta { -0x112233 => palette.a, _ => palette.b }) }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with("P3")),
            "expected P3 {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_r1_cfg_test_nested_predicates() {
    for allowed in [
        "fn f() { #[cfg(all(feature = \"extra\", test))] let _ = div().p(px(13.0)); }",
        "fn f() { #[cfg(all(not(windows), test))] let _ = div().p(px(13.0)); }",
        "fn f() { #[cfg(all(not(target_os = \"windows\"), all(feature = \"x\", test)))] let _ = div().p(px(13.0)); }",
        "fn f(n: u8) -> Div { match n { #[cfg(all(feature = \"extra\", test))] 1 => div().p(px(13.0)), _ => div() } }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }

    for body in [
        "fn f() { #[cfg(any(test, feature = \"extra\"))] let _ = div().p(px(13.0)); }",
        "fn f() { #[cfg(not(test))] let _ = div().p(px(13.0)); }",
        "fn f() { #[cfg(all(test, =))] let _ = div().p(px(13.0)); }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with("P1")),
            "expected P1 {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_r1_consts_inside_expr_and_stmt_macros() {
    for body in [
        "fn f() -> Div { scoped! { const PAD: f32 = 13.0; div().p(px(PAD)) } }",
        "fn f() -> Div { define_const! { const PAD: f32 = 13.0; }; div().p(px(PAD)) }",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with("P2")),
            "expected P2 {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_r1_color_match_const_patterns() {
    for body in [
        "const BLACK: u32 = 0x000000;\nfn f(c: u32, p: &ThemePalette) -> Rgba { rgb(match c { BLACK => p.a, _ => p.b }) }",
        "struct S;\nimpl S {\n    const BLACK: u32 = 0x000000;\n    fn f(c: u32, p: &ThemePalette) -> Rgba { rgb(match c { Self::BLACK => p.a, _ => p.b }) }\n}",
    ] {
        let found = direct_design_values(GPUI_PANE, body);
        assert!(
            found.iter().any(|v| v.message.starts_with("P2")),
            "expected P2 {DIRECT_DESIGN_VALUE} for {body:?}, got {found:?}"
        );
    }

    let allowed = direct_design_values(
        GPUI_PANE,
        "const TIER: u8 = 1;\nfn f(c: u8, p: &ThemePalette) -> Rgba { rgb(match c { TIER => p.a, _ => p.b }) }",
    );
    assert!(
        allowed.is_empty(),
        "expected small int const pattern allowed, got {allowed:?}"
    );
}

#[test]
fn gpui_direct_design_value_r1_raw_ident_uppercase_ctor() {
    for allowed in [
        "fn f(c: Option<Rgba>) -> f32 { match c { r#Some(Rgba { r, .. }) => r, None => 0.0 } }",
        "fn f(c: Option<Rgba>) -> f32 { let r; r#Some(Rgba { r, .. }) = c; r }",
    ] {
        let found = direct_design_values(GPUI_PANE, allowed);
        assert!(
            found.is_empty(),
            "expected no {DIRECT_DESIGN_VALUE} for {allowed:?}, got {found:?}"
        );
    }
}

#[test]
fn gpui_direct_design_value_r1_struct_path_const_args() {
    let found = direct_design_values(
        GPUI_PANE,
        "fn f() -> Rgba { rgb(Color::<0x112233> {}.into()) }",
    );
    assert_eq!(found.len(), 1, "expected 1 P3 finding, got {found:?}");
    assert!(
        found[0].message.starts_with("P3") && found[0].message.contains("`0x112233`"),
        "expected P3 with `0x112233`, got {found:?}"
    );
}

const TOKEN_BASELINE: &str = "experiments/desk-gpui/design-token-baseline.json";
const TOKEN_PANE: &str = "experiments/desk-gpui/crates/desk-gpui/src/reports_pane.rs";
const TOKEN_PANE_BODY: &str =
    "pub fn header() -> Div {\n    div()\n        .p(px(12.0))\n        .gap_1()\n}\n";

fn token_baseline_json(entries: &[(&str, [usize; 4])]) -> String {
    let rows: Vec<String> = entries
        .iter()
        .map(|(path, c)| {
            format!(
                "    \"{path}\": {{ \"P1\": {}, \"P2\": {}, \"P3\": {}, \"P4\": {} }}",
                c[0], c[1], c[2], c[3]
            )
        })
        .collect();
    if rows.is_empty() {
        "{\n  \"files\": {}\n}\n".to_string()
    } else {
        format!("{{\n  \"files\": {{\n{}\n  }}\n}}\n", rows.join(",\n"))
    }
}

fn token_repo(prefix: &str, baseline: Option<&str>) -> TempDir {
    let repo = TempDir::new(prefix);
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    repo.write(TOKEN_PANE, TOKEN_PANE_BODY);
    repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/theme.rs",
        "pub fn f() -> Pixels { px(13.0) }\n",
    );
    if let Some(text) = baseline {
        repo.write(TOKEN_BASELINE, text);
    }
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init"]);
    repo
}

fn check_tokens(repo: &TempDir) -> Output {
    let root = repo.path().to_str().expect("utf8 path");
    run_cli(
        &[
            "--base",
            "main",
            "--check-design-tokens",
            "--repo-root",
            root,
        ],
        &[],
    )
}

#[test]
fn design_token_baseline_print_matches_tree_counts() {
    let repo = token_repo("token-print", None);
    let root = repo.path().to_str().expect("utf8 path");
    let out = run_cli(&["--print-design-token-baseline", "--repo-root", root], &[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])
    );
}

#[test]
fn design_token_baseline_fails_when_a_file_count_rises() {
    let repo = token_repo(
        "token-rise",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    let same = check_tokens(&repo);
    assert_eq!(
        same.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&same.stderr)
    );

    repo.write(
        TOKEN_PANE,
        &format!("{TOKEN_PANE_BODY}pub fn body() -> Div {{\n    div().p(px(13.0))\n}}\n"),
    );
    let rose = check_tokens(&repo);
    assert_eq!(rose.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&rose.stderr);
    assert!(
        stderr.contains(&format!(
            "[{DIRECT_DESIGN_VALUE}] {TOKEN_PANE}:1: P1 count 2 exceeds 1 in {TOKEN_BASELINE}"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains(": P4 count"), "{stderr}");

    repo.write(
        TOKEN_PANE,
        "pub fn header() -> Div {\n    div()\n        .gap_1()\n}\n",
    );
    let dropped = check_tokens(&repo);
    assert_eq!(dropped.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&dropped.stderr);
    assert!(
        stderr.contains(&format!(
            "[{DIRECT_DESIGN_VALUE}] {TOKEN_BASELINE}:1: P1 baseline for {TOKEN_PANE} is 1 but the file has 0; lower it to 0"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains("P4 baseline"), "{stderr}");

    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(TOKEN_PANE, [0, 0, 0, 1])]),
    );
    let lowered = check_tokens(&repo);
    assert_eq!(
        lowered.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&lowered.stderr)
    );
}

#[test]
fn design_token_baseline_rejects_entries_for_missing_paths() {
    let repo = token_repo(
        "token-deleted",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    run_git_cmd(repo.path(), &["rm", "-q", TOKEN_PANE]);
    repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/other_pane.rs",
        "pub fn f() -> Div { div() }\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    let stale = check_tokens(&repo);
    assert_eq!(stale.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&stale.stderr);
    assert!(
        stderr.contains(&format!(
            "{TOKEN_BASELINE}:1: entry {TOKEN_PANE} names no tracked source file"
        )),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_moves_an_entry_only_with_a_git_rename() {
    let renamed = "experiments/desk-gpui/crates/desk-gpui/src/reports_view.rs";
    let repo = token_repo(
        "token-rename",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    run_git_cmd(repo.path(), &["mv", TOKEN_PANE, renamed]);
    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(renamed, [1, 0, 0, 1])]),
    );
    let moved = check_tokens(&repo);
    assert_eq!(
        moved.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );

    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(renamed, [2, 0, 0, 1])]),
    );
    let rose = check_tokens(&repo);
    assert_eq!(rose.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&rose.stderr);
    assert!(
        stderr.contains(&format!("P1 baseline for {renamed} rises from 1 to 2")),
        "{stderr}"
    );

    let unrelated = "experiments/desk-gpui/crates/desk-gpui/src/unrelated_pane.rs";
    let copy = token_repo(
        "token-norename",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    run_git_cmd(copy.path(), &["rm", "-q", TOKEN_PANE]);
    copy.write(
        unrelated,
        "pub fn other() -> Div {\n    div().w(px(40.0)).h_8()\n}\n",
    );
    run_git_cmd(copy.path(), &["add", "."]);
    copy.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(unrelated, [1, 0, 0, 1])]),
    );
    let moved_without_rename = check_tokens(&copy);
    assert_eq!(moved_without_rename.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&moved_without_rename.stderr);
    assert!(
        stderr.contains(&format!("P1 baseline for {unrelated} rises from 0 to 1")),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_rename_from_an_exempt_path_carries_no_allowance() {
    let gallery = "experiments/desk-gpui/crates/desk-gpui/src/gallery/g.rs";
    let target = "experiments/desk-gpui/crates/desk-gpui/src/a.rs";
    let repo = token_repo(
        "token-gallery",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    repo.write(gallery, "pub fn g() -> Div {\n    div().p(px(7.0))\n}\n");
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-q", "-m", "gallery"]);

    run_git_cmd(repo.path(), &["mv", gallery, target]);
    let unlisted = check_tokens(&repo);
    assert_eq!(unlisted.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&unlisted.stderr);
    assert!(
        stderr.contains(&format!("{target}:1: P1 count 1 exceeds 0")),
        "{stderr}"
    );

    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(target, [1, 0, 0, 0]), (TOKEN_PANE, [1, 0, 0, 1])]),
    );
    let listed = check_tokens(&repo);
    assert_eq!(listed.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&listed.stderr);
    assert!(
        stderr.contains(&format!("P1 baseline for {target} rises from 0 to 1")),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_staged_reads_the_index() {
    let repo = token_repo(
        "token-staged",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    let root = repo.path().to_str().expect("utf8 path");
    let staged = || {
        run_cli(
            &["--staged", "--check-design-tokens", "--repo-root", root],
            &[],
        )
    };

    repo.write(
        TOKEN_PANE,
        &format!("{TOKEN_PANE_BODY}pub fn body() -> Div {{\n    div().p(px(13.0))\n}}\n"),
    );
    run_git_cmd(repo.path(), &["add", TOKEN_PANE]);
    repo.write(TOKEN_PANE, TOKEN_PANE_BODY);
    let raised = staged();
    assert_eq!(raised.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&raised.stderr);
    assert!(
        stderr.contains(&format!("{TOKEN_PANE}:1: P1 count 2 exceeds 1")),
        "{stderr}"
    );

    run_git_cmd(repo.path(), &["add", TOKEN_PANE]);
    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(TOKEN_PANE, [2, 0, 0, 1])]),
    );
    let unstaged_baseline = staged();
    assert_eq!(
        unstaged_baseline.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&unstaged_baseline.stderr)
    );

    run_git_cmd(repo.path(), &["add", TOKEN_BASELINE]);
    let staged_baseline = staged();
    assert_eq!(staged_baseline.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&staged_baseline.stderr);
    assert!(
        stderr.contains(&format!(
            "P1 baseline for {TOKEN_PANE} rises from 1 to 2 against HEAD"
        )),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_staged_renames_come_from_the_index() {
    let copy = "experiments/desk-gpui/crates/desk-gpui/src/reports_copy.rs";
    let repo = token_repo(
        "token-staged-rename",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    repo.write(copy, TOKEN_PANE_BODY);
    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(copy, [1, 0, 0, 1]), (TOKEN_PANE, [1, 0, 0, 1])]),
    );
    run_git_cmd(repo.path(), &["add", copy, TOKEN_BASELINE]);
    fs::remove_file(repo.path().join(TOKEN_PANE)).expect("remove working copy");

    let root = repo.path().to_str().expect("utf8 path");
    let out = run_cli(
        &["--staged", "--check-design-tokens", "--repo-root", root],
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "P1 baseline for {copy} rises from 0 to 1 against HEAD"
        )),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_ignores_untracked_scratch_files() {
    let repo = token_repo(
        "token-untracked",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/scratch.rs",
        "pub fn s() -> Div { div().p(px(13.0)).gap_2() }\n",
    );
    let out = check_tokens(&repo);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn design_token_baseline_scans_sibling_gpui_crates_and_rejects_fake_theme() {
    let pane_view = "experiments/desk-gpui/crates/desk-pane-chat/src/view.rs";
    let fake_theme = "experiments/desk-gpui/crates/desk-pane-chat/src/theme.rs";
    let ui_kit_theme = "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs";
    let protocol_lib = "experiments/desk-gpui/crates/desk-protocol/src/lib.rs";
    let repo = token_repo(
        "token-multicrate",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    repo.write(pane_view, "pub fn v() -> Div { div().p(px(13.0)) }\n");
    repo.write(
        fake_theme,
        "pub fn t() -> Div { div().bg(rgb(0x112233)) }\n",
    );
    repo.write(
        ui_kit_theme,
        "pub fn ok() -> Div { div().bg(rgb(0x112233)) }\n",
    );
    repo.write(
        protocol_lib,
        "pub fn proto() -> Div { div().bg(rgb(0x112233)) }\n",
    );
    run_git_cmd(
        repo.path(),
        &["add", pane_view, fake_theme, ui_kit_theme, protocol_lib],
    );

    let out = check_tokens(&repo);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(pane_view) && stderr.contains("P1 count 1 exceeds 0"),
        "{stderr}"
    );
    assert!(
        stderr.contains(fake_theme) && stderr.contains("P3 count 1 exceeds 0"),
        "{stderr}"
    );
    assert!(!stderr.contains(ui_kit_theme), "{stderr}");
    assert!(!stderr.contains(protocol_lib), "{stderr}");
}

#[test]
fn design_token_baseline_fails_fast_without_the_source_tree() {
    let repo = TempDir::new("token-noroot");
    run_git_cmd(repo.path(), &["init", "-b", "main"]);
    repo.write("README.md", "x\n");
    repo.write(TOKEN_BASELINE, &token_baseline_json(&[]));
    run_git_cmd(repo.path(), &["add", "."]);
    run_git_cmd(repo.path(), &["commit", "-m", "init"]);
    let out = check_tokens(&repo);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("no tracked .rs files under experiments/desk-gpui/crates"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn design_token_check_requires_a_base_or_staged_source() {
    let repo = token_repo(
        "token-nosource",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    let root = repo.path().to_str().expect("utf8 path");
    let diff_file = repo.path().join("empty.diff");
    fs::write(&diff_file, "").expect("write diff file");
    let diff_file = diff_file.to_str().expect("utf8 path");
    for args in [
        vec!["--check-design-tokens", "--repo-root", root],
        vec![
            "--diff-file",
            diff_file,
            "--check-design-tokens",
            "--repo-root",
            root,
        ],
        vec![
            "--diff",
            "HEAD..HEAD",
            "--check-design-tokens",
            "--repo-root",
            root,
        ],
    ] {
        let out = run_cli(&args, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr)
                .contains("--check-design-tokens requires --base <ref> or --staged"),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn design_token_baseline_counts_each_class_once_per_color_call() {
    let repo = token_repo("token-mixed-color", None);
    repo.write(
        TOKEN_PANE,
        "const LOCAL_H: f32 = 0.5;\npub fn c() -> Hsla {\n    hsla(LOCAL_H, 0.5, 0.5, 1.0)\n}\n",
    );
    run_git_cmd(repo.path(), &["add", "."]);
    let root = repo.path().to_str().expect("utf8 path");
    let out = run_cli(&["--print-design-token-baseline", "--repo-root", root], &[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        token_baseline_json(&[(TOKEN_PANE, [0, 1, 1, 0])])
    );
}

#[test]
fn design_token_baseline_requires_zero_for_unlisted_files_and_missing_baseline() {
    let repo = token_repo(
        "token-unlisted",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    let new_pane = "experiments/desk-gpui/crates/desk-gpui/src/features/qa/pane.rs";
    repo.write(new_pane, "pub fn f() -> Div { div().gap_2() }\n");
    run_git_cmd(repo.path(), &["add", new_pane]);
    let unlisted = check_tokens(&repo);
    assert_eq!(unlisted.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&unlisted.stderr);
    assert!(
        stderr.contains(&format!("{new_pane}:1: P4 count 1 exceeds 0")),
        "{stderr}"
    );

    let bare = token_repo("token-missing", None);
    let missing = check_tokens(&bare);
    assert_eq!(missing.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        stderr.contains(&format!("{TOKEN_PANE}:1: P1 count 1 exceeds 0")),
        "{stderr}"
    );
}

#[test]
fn design_token_baseline_cannot_rise_against_the_base_commit() {
    let repo = token_repo(
        "token-ratchet",
        Some(&token_baseline_json(&[(TOKEN_PANE, [1, 0, 0, 1])])),
    );
    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(TOKEN_PANE, [2, 0, 0, 1])]),
    );
    let raised = check_tokens(&repo);
    assert_eq!(raised.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&raised.stderr);
    assert!(
        stderr.contains(&format!(
            "[{DIRECT_DESIGN_VALUE}] {TOKEN_BASELINE}:1: P1 baseline for {TOKEN_PANE} rises from 1 to 2"
        )),
        "{stderr}"
    );

    let other = "experiments/desk-gpui/crates/desk-gpui/src/settings_pane.rs";
    repo.write(
        TOKEN_BASELINE,
        &token_baseline_json(&[(other, [0, 0, 0, 3]), (TOKEN_PANE, [1, 0, 0, 1])]),
    );
    let added = check_tokens(&repo);
    assert_eq!(added.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&added.stderr);
    assert!(
        stderr.contains(&format!("P4 baseline for {other} rises from 0 to 3")),
        "{stderr}"
    );

    repo.write(TOKEN_PANE, "pub fn header() -> Div {\n    div()\n}\n");
    repo.write(TOKEN_BASELINE, &token_baseline_json(&[]));
    let lowered = check_tokens(&repo);
    assert_eq!(
        lowered.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&lowered.stderr)
    );
}

#[test]
fn design_token_baseline_rejects_malformed_baseline() {
    for bad in [
        "{\"files\": {\"a.rs\": {\"P1\": 1.5}}}",
        "{\"files\": {\"a.rs\": {\"P9\": 1}}}",
        "{\"files\": {\"a.rs\": {\"P1\": -1}}}",
        "{\"files\": {}, \"extra\": {}}",
        "{\"files\": {\"a.rs\": {\"P1\": 1}, \"a.rs\": {\"P1\": 1}}}",
        "{\"files\": {}} trailing",
        "[]",
    ] {
        let repo = token_repo("token-malformed", Some(bad));
        let out = check_tokens(&repo);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{bad}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn check_adr_ci_stage2_runs_design_token_baseline_check() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let script_src = manifest_dir
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .join("tools/check-adr-ci.sh");
    let script_body = fs::read_to_string(&script_src).expect("read tools/check-adr-ci.sh");

    let sandbox = TempDir::new("ci-stage2-tokens");
    let args_file = sandbox.path().join("lint-args.txt");
    sandbox.write("tools/check-adr-ci.sh", &script_body);
    sandbox.write(
        "tools/lint-diff.sh",
        &format!(
            "#!/bin/sh\necho \"$@\" > '{}'\nexit 1\n",
            args_file.display()
        ),
    );
    sandbox.write("bin/cargo", "#!/bin/sh\nexit 0\n");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for rel in ["tools/check-adr-ci.sh", "tools/lint-diff.sh", "bin/cargo"] {
            let p = sandbox.path().join(rel);
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod +x");
        }
    }

    let path_env = format!("{}:/usr/bin:/bin", sandbox.path().join("bin").display());
    let out = Command::new("bash")
        .arg(sandbox.path().join("tools/check-adr-ci.sh"))
        .args(["--base", "main"])
        .env("PATH", &path_env)
        .env_remove("CI")
        .output()
        .expect("run check-adr-ci");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("[stage 2/12]"));
    let args = fs::read_to_string(&args_file).expect("stage 2 invoked lint-diff.sh");
    let args: Vec<&str> = args.split_whitespace().collect();
    assert_eq!(
        args,
        [
            "--base",
            "main",
            "--check-manifests",
            "--check-design-tokens",
            "--check-pending-zero",
            "--check-dead-writes",
            "--dead-write-mode",
            "ratchet"
        ]
    );
}

#[test]
fn server_rs_blocks_desk_gpui_deps_across_all_sections_and_diff() {
    let ok_repo = TempDir::new("srv-deps-ok");
    ok_repo.write(
        "server-rs/Cargo.toml",
        "[workspace]\nmembers = [\"crates/af-protocol\", \"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
    );
    ok_repo.write(
        "server-rs/crates/af-protocol/Cargo.toml",
        "[package]\nname = \"af-protocol\"\n[lints]\nworkspace = true\n",
    );
    ok_repo.write(
        "server-rs/crates/af-desk-server/Cargo.toml",
        "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n[dependencies]\naf-protocol = { path = \"../af-protocol\" }\n[dev-dependencies]\nserde_json = \"1\"\n",
    );
    ok_repo.write(
        "experiments/desk-gpui/Cargo.toml",
        "[workspace]\nmembers = [\"crates/desk-protocol\"]\n",
    );
    ok_repo.write(
        "experiments/desk-gpui/crates/desk-protocol/Cargo.toml",
        "[package]\nname = \"desk-protocol\"\n[lints]\nrust.unsafe_code = \"forbid\"\n[dependencies]\naf-protocol = { path = \"../../../../server-rs/crates/af-protocol\" }\n",
    );
    let ok_v = check_manifests_in_dir(ok_repo.path());
    assert!(ok_v.is_empty(), "unexpected violations: {ok_v:?}");

    let bad_repo = TempDir::new("srv-deps-bad");
    bad_repo.write(
        "experiments/desk-gpui/Cargo.toml",
        "[workspace]\nmembers = [\"crates/desk-protocol\", \"crates/desk-e2e\"]\n",
    );
    bad_repo.write(
        "experiments/desk-gpui/crates/desk-protocol/Cargo.toml",
        "[package]\nname = \"desk-protocol\"\n[lints]\nrust.unsafe_code = \"forbid\"\n",
    );
    bad_repo.write(
        "experiments/desk-gpui/crates/desk-e2e/Cargo.toml",
        "[package]\nname = \"desk-e2e\"\n[lints]\nrust.unsafe_code = \"forbid\"\n",
    );
    bad_repo.write(
        "server-rs/Cargo.toml",
        concat!(
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\", \"crates/c\", \"crates/d\", \"crates/e\"]\n",
            "[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[workspace.dependencies]\ndesk-protocol = { path = \"../experiments/desk-gpui/crates/desk-protocol\" }\n",
        ),
    );
    bad_repo.write(
        "server-rs/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\n[lints]\nworkspace = true\n[dependencies]\ndesk-gpui = { path = \"../../../experiments/desk-gpui/crates/desk-gpui\" }\n",
    );
    bad_repo.write(
        "server-rs/crates/b/Cargo.toml",
        "[package]\nname = \"b\"\n[lints]\nworkspace = true\n[dev-dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
    );
    bad_repo.write(
        "server-rs/crates/c/Cargo.toml",
        "[package]\nname = \"c\"\n[lints]\nworkspace = true\n[build-dependencies]\nalias_e2e = { package = \"desk-e2e\", path = \"../../../experiments/desk-gpui/crates/desk-e2e\" }\n",
    );
    bad_repo.write(
        "server-rs/crates/d/Cargo.toml",
        concat!(
            "[package]\nname = \"d\"\n[lints]\nworkspace = true\n",
            "[target.'cfg(unix)'.dev-dependencies]\n",
            "proto = { package = \"desk_protocol\", version = \"0.1\" }\n",
        ),
    );
    bad_repo.write(
        "server-rs/crates/e/Cargo.toml",
        concat!(
            "[package]\nname = \"e\"\n[lints]\nworkspace = true\n",
            "dependencies.desk-protocol.workspace = true\n",
            "[dev-dependencies.alias_path]\n",
            "path = \"../../../experiments/desk-gpui/crates/desk-protocol\"\n",
        ),
    );
    let bad_v = check_manifests_in_dir(bad_repo.path());
    for expected_path in [
        "server-rs/Cargo.toml",
        "server-rs/crates/a/Cargo.toml",
        "server-rs/crates/b/Cargo.toml",
        "server-rs/crates/c/Cargo.toml",
        "server-rs/crates/d/Cargo.toml",
        "server-rs/crates/e/Cargo.toml",
    ] {
        assert!(
            bad_v
                .iter()
                .any(|v| v.path == expected_path && v.rule == "no-server-rs-to-desk-gpui-dep"),
            "missing no-server-rs-to-desk-gpui-dep violation for {expected_path}: {bad_v:?}"
        );
    }

    for diff_body in [
        "[dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[dev-dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[build-dependencies]\nalias = { package = \"desk-protocol\", version = \"0.1\" }\n",
        "[target.'cfg(unix)'.dev-dependencies]\nhelper = { path = \"../../../experiments/desk-gpui/crates/desk-gpui\" }\n",
        "[dependencies]\ndesk-protocol = {}\n",
        "[dependencies.desk-protocol]\n",
    ] {
        let diff = make_added_file_diff("server-rs/crates/af-desk-server/Cargo.toml", diff_body);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "no-server-rs-to-desk-gpui-dep"
            ),
            "expected diff violation for:\n{diff_body}"
        );
    }

    let ws_diff = make_added_file_diff(
        "server-rs/Cargo.toml",
        "[workspace.dependencies]\ndesk-protocol = { path = \"../experiments/desk-gpui/crates/desk-protocol\" }\n",
    );
    assert!(has_rule(
        &lint_diff_text(&ws_diff, false),
        "no-server-rs-to-desk-gpui-dep"
    ));
}

#[test]
fn server_rs_dep_guard_blocks_toml_triple_quotes_unicode_escapes_replace_and_underscore_tables() {
    let safe_repo = TempDir::new("srv-deps-toml-safe");
    safe_repo.write(
        "server-rs/Cargo.toml",
        concat!(
            "[workspace]\nmembers = [\"crates/af-protocol\", \"crates/af-desk-server\"]\n",
            "[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
            "[workspace.dependencies]\n",
            "serde = { version = '''1.0''', features = [\"\"\"\nderive\"\"\"] }\n",
        ),
    );
    safe_repo.write(
        "server-rs/crates/af-protocol/Cargo.toml",
        concat!(
            "[package]\nname = \"af-protocol\"\n",
            "description = \"\"\"\n# not a comment\nline\\b\\f\\u0061\\U00000062\"\"\"\n",
            "[lints]\nworkspace = true\n",
        ),
    );
    safe_repo.write(
        "server-rs/crates/af-desk-server/Cargo.toml",
        concat!(
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n",
            "[dependencies]\n",
            "af-protocol = { path = \"\\u002e\\u002e/af-protocol\" }\n",
            "[dev_dependencies]\n",
            "serde_json = '''1'''\n",
        ),
    );
    let safe_v = check_manifests_in_dir(safe_repo.path());
    assert!(
        safe_v.is_empty(),
        "valid triple-quoted/escaped Cargo.toml must pass: {safe_v:?}"
    );
    let safe_diff = make_added_file_diff(
        "server-rs/crates/af-desk-server/Cargo.toml",
        "[dependencies]\naf-protocol = { path = '''../af-protocol''' }\n",
    );
    assert!(lint_diff_text(&safe_diff, false).is_empty());

    let bypass_bodies = [
        "[dev-dependencies]\nfoo = { package = '''desk-protocol''', path = '''../../../experiments/desk-gpui/crates/desk-protocol''' }\n",
        "[dependencies]\nfoo = { package = \"\"\"\ndesk-protocol\"\"\", path = \"\"\"\n# keep inside string\n../../../experiments/desk-gpui/crates/desk-protocol\"\"\" }\n",
        "[dependencies]\nfoo = { package = \"\"\"desk-\\\n  protocol\"\"\", version = \"0.1\" }\n",
        "[dependencies]\nfoo = { package = \"\\u0064\\u0065sk-protocol\", version = \"0.1\" }\n",
        "[dependencies]\nfoo = { path = \"\\U0000002e\\u002e/../..\\u002fexperiments/desk-gpui/crates/desk-protocol\" }\n",
        "[dependencies]\n\"\\u0064esk-protocol\" = \"0.1\"\n",
        "[dependencies]\nfoo = { package = '''desk-'quoted'noop''', path = '''../../../experiments/desk-gpui/crates/desk-protocol''' }\n",
        "[replace]\n\"desk-protocol:0.1.0\" = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[replace.\"https://github.com/rust-lang/crates.io-index#desk-protocol:0.1.0\"]\npath = \"../other\"\n",
        "[replace]\n\"serde:1.0.0\" = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[dev_dependencies]\ndesk-protocol = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[build_dependencies]\nalias = { package = \"desk-gpui\", version = \"0.1\" }\n",
        "[target.'cfg(unix)'.dev_dependencies]\ndesk-protocol = \"0.1\"\n",
        "[target.'cfg(unix)'.build_dependencies]\nalias = { path = \"../../../experiments/desk-gpui/crates/desk-protocol\" }\n",
    ];

    for (idx, body) in bypass_bodies.iter().enumerate() {
        let diff = make_added_file_diff("server-rs/crates/af-desk-server/Cargo.toml", body);
        assert!(
            has_rule(
                &lint_diff_text(&diff, false),
                "no-server-rs-to-desk-gpui-dep"
            ),
            "case #{idx} must fail check_cargo_toml_diff:\n{body}"
        );

        let repo = TempDir::new(&format!("srv-deps-bypass-{idx}"));
        repo.write(
            "server-rs/Cargo.toml",
            "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        );
        repo.write(
            "server-rs/crates/af-desk-server/Cargo.toml",
            &format!("[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n{body}"),
        );
        assert!(
            has_rule(
                &check_manifests_in_dir(repo.path()),
                "no-server-rs-to-desk-gpui-dep"
            ),
            "case #{idx} must fail check_manifests_in_dir:\n{body}"
        );
    }

    for ws_body in [
        "[workspace.dev_dependencies]\ndesk-protocol = { path = \"../experiments/desk-gpui/crates/desk-protocol\" }\n",
        "[workspace.build_dependencies]\nalias = { package = \"desk-gpui\", version = \"0.1\" }\n",
        "[workspace.dependencies]\nfoo = { package = \"\"\"\ndesk-protocol\"\"\", path = '''../experiments/desk-gpui/crates/desk-protocol''' }\n",
    ] {
        let ws_diff = make_added_file_diff("server-rs/Cargo.toml", ws_body);
        assert!(
            has_rule(
                &lint_diff_text(&ws_diff, false),
                "no-server-rs-to-desk-gpui-dep"
            ),
            "workspace case must fail diff:\n{ws_body}"
        );

        let repo = TempDir::new("srv-deps-ws-bypass");
        repo.write(
            "server-rs/Cargo.toml",
            &format!(
                "[workspace]\nmembers = [\"crates/af-desk-server\"]\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n{ws_body}"
            ),
        );
        repo.write(
            "server-rs/crates/af-desk-server/Cargo.toml",
            "[package]\nname = \"af-desk-server\"\n[lints]\nworkspace = true\n",
        );
        assert!(has_rule(
            &check_manifests_in_dir(repo.path()),
            "no-server-rs-to-desk-gpui-dep"
        ));
    }
}

fn run_ds_registry_cli(repo: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"));
    cmd.current_dir(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("AF_DS_GUARD_OFF")
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .env_remove("ADR_ALLOW_LEGACY_TS");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run af-adr-lint")
}

fn init_ds_registry_repo(prefix: &str, base_manifest: &str) -> TempDir {
    let repo = TempDir::new(prefix);
    run_git_cmd(repo.path(), &["init", "-q", "-b", "main"]);
    repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, base_manifest);
    repo.write(af_adr_lint::rules::DS_SHARED_PARTS_LIST, "");
    repo.write(
        "app/apps/web/src/components/ui/brand-logo.tsx",
        "export function BrandLogo() { return null; }\n",
    );
    repo.write(
        "app/apps/web/src/components/nara/nara-ask.tsx",
        "export function AskCardSurface() { return null; }\n",
    );
    repo.write(
        "app/apps/web/src/components/shell/header.tsx",
        "import { BrandLogo } from \"../ui/brand-logo\";\nimport { AskCardSurface } from \"../nara/nara-ask\";\nexport const Header = () => <><BrandLogo /><AskCardSurface /></>;\n",
    );
    run_git_cmd(repo.path(), &["add", "-A"]);
    run_git_cmd(repo.path(), &["commit", "-q", "-m", "base"]);
    repo
}

#[test]
fn shared_parts_registry_rejects_weakening_on_staged_and_base() {
    let base_manifest = r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#;

    let cases: &[(&str, &str, &str)] = &[
        (
            "removed-id",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card` was removed",
        ),
        (
            "duplicate-id",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "brand_logo",
      "label": "Brand Logo Dup",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "duplicate shared part id `brand_logo`",
        ),
        (
            "removed-platform",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {}
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "platform `web` mapping for shared part `brand_logo` was removed",
        ),
        (
            "empty-platform-object",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {}
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "platform `web` mapping for shared part `brand_logo` must be a non-empty object",
        ),
        (
            "shrunk-suffixes",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card` removed `forbidden_suffixes` entry `ask_card`",
        ),
        (
            "expanded-exclude-prefixes",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components"]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card.web` expanded `exclude_prefixes` with `app/apps/web/src/components`",
        ),
        (
            "expanded-exclude-boundary",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara2"]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card.web` expanded `exclude_prefixes` with `app/apps/web/src/components/nara2`",
        ),
        (
            "expanded-exclude-empty",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": [""]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card.web` expanded `exclude_prefixes` with ``",
        ),
        (
            "expanded-exclude-traversal",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara/../pages"]
        }
      }
    }
  ]
}"#,
            "shared part `ask_card.web` expanded `exclude_prefixes` with `app/apps/web/src/components/nara/../pages`",
        ),
        (
            "shadow-platform-exclude",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        },
        "web_shadow": {
          "canonical_path": "experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs",
          "symbol": "brand_logo_with_ring",
          "search_roots": ["experiments/desk-gpui/crates"],
          "exclude_prefixes": ["app/apps/web/src/components/shell"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "new platform `brand_logo.web_shadow` `exclude_prefixes` entry `app/apps/web/src/components/shell` overlaps existing platform `brand_logo.web` search_roots",
        ),
        (
            "cross-platform-exclude",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        },
        "ios": {
          "canonical_path": "mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowDesignSystem/BrandLogoView.swift",
          "symbol": "BrandLogoView",
          "search_roots": ["mobile/ios/Packages/AgentFlowKit/Sources"],
          "exclude_prefixes": ["app/apps/web/src/components/shell"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "new platform `brand_logo.ios` `exclude_prefixes` entry `app/apps/web/src/components/shell` overlaps existing platform `brand_logo.web` search_roots",
        ),
        (
            "shadow-platform-canonical",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        },
        "web2": {
          "canonical_path": "app/apps/web/src/components/shell/dup-logo.tsx",
          "symbol": "DupBrandLogo",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": []
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "new platform `brand_logo.web2` `canonical_path` `app/apps/web/src/components/shell/dup-logo.tsx` overlaps existing platform `brand_logo.web` search_roots",
        ),
        (
            "new-part-invalid-exclude",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    },
    {
      "id": "new_part",
      "label": "New Part",
      "forbidden_suffixes": ["NewPart"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/new-part.tsx",
          "symbol": "NewPart",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/../pages"]
        }
      }
    }
  ]
}"#,
            "new shared part `new_part.web` has invalid `exclude_prefixes` entry",
        ),
        (
            "non-string-exclude-entry",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": [123]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "field `exclude_prefixes` must contain only strings",
        ),
        (
            "corrupt-current-json",
            "{ broken",
            "failed to parse design/tokens/shared-parts.json",
        ),
        (
            "changed-canonical-path",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/other-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "changed `canonical_path`",
        ),
        (
            "changed-symbol",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "RenamedLogo",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "changed `symbol`",
        ),
        (
            "removed-search-root",
            r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#,
            "removed `search_roots` entry `app/apps/web/shared`",
        ),
    ];

    for (label, next_manifest, expected_msg) in cases {
        let repo = init_ds_registry_repo(label, base_manifest);
        repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, next_manifest);
        run_git_cmd(
            repo.path(),
            &["add", af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST],
        );

        let staged_out = run_ds_registry_cli(repo.path(), &["--staged"], &[]);
        let staged_err = String::from_utf8_lossy(&staged_out.stderr);
        assert!(
            !staged_out.status.success()
                && staged_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
                && staged_err.contains(expected_msg),
            "case `{label}` --staged should reject `{expected_msg}`, got:\n{staged_err}"
        );

        if *label == "removed-id" {
            repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, base_manifest);
            let isolated_out = run_ds_registry_cli(repo.path(), &["--staged"], &[]);
            let isolated_err = String::from_utf8_lossy(&isolated_out.stderr);
            assert!(
                !isolated_out.status.success() && isolated_err.contains(expected_msg),
                "--staged must check index even when working tree is restored:\n{isolated_err}"
            );
            for kill_env in [
                af_adr_lint::rules::DS_GUARD_DISABLE_ENV,
                "AFDESK_B_OFF",
                "AF_B_OFF",
            ] {
                let off_out = run_ds_registry_cli(repo.path(), &["--staged"], &[(kill_env, "1")]);
                assert!(
                    off_out.status.success(),
                    "kill switch {kill_env}=1 should disable registry guard, got:\n{}",
                    String::from_utf8_lossy(&off_out.stderr)
                );
            }
            repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, next_manifest);
        }

        run_git_cmd(repo.path(), &["checkout", "-q", "-b", "feat"]);
        run_git_cmd(repo.path(), &["commit", "-q", "-m", "weaken"]);
        let base_out = run_ds_registry_cli(repo.path(), &["--base", "main"], &[]);
        let base_err = String::from_utf8_lossy(&base_out.stderr);
        assert!(
            !base_out.status.success()
                && base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
                && base_err.contains(expected_msg),
            "case `{label}` --base main should reject `{expected_msg}`, got:\n{base_err}"
        );
    }

    let trailing_slash_base = base_manifest.replace(
        "\"exclude_prefixes\": [\"app/apps/web/src/components/nara\"]",
        "\"exclude_prefixes\": [\"app/apps/web/src/components/nara/\"]",
    );
    let ts_repo = init_ds_registry_repo("trailing-slash-expand", &trailing_slash_base);
    ts_repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, base_manifest);
    run_git_cmd(
        ts_repo.path(),
        &["add", af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST],
    );
    let ts_staged = run_ds_registry_cli(ts_repo.path(), &["--staged"], &[]);
    let ts_err = String::from_utf8_lossy(&ts_staged.stderr);
    assert!(
        !ts_staged.status.success()
            && ts_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && ts_err
                .contains("expanded `exclude_prefixes` with `app/apps/web/src/components/nara`"),
        "trailing slash widening must fail:\n{ts_err}"
    );
    run_git_cmd(ts_repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(ts_repo.path(), &["commit", "-q", "-m", "widen-slash"]);
    let ts_base = run_ds_registry_cli(ts_repo.path(), &["--base", "main"], &[]);
    let ts_base_err = String::from_utf8_lossy(&ts_base.stderr);
    assert!(
        !ts_base.status.success()
            && ts_base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && ts_base_err
                .contains("expanded `exclude_prefixes` with `app/apps/web/src/components/nara`"),
        "trailing slash widening on --base main must fail:\n{ts_base_err}"
    );

    let corrupt_base_repo = init_ds_registry_repo("corrupt-base", "{ broken");
    corrupt_base_repo.write(af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST, base_manifest);
    run_git_cmd(
        corrupt_base_repo.path(),
        &["add", af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST],
    );
    let cb_staged = run_ds_registry_cli(corrupt_base_repo.path(), &["--staged"], &[]);
    let cb_err = String::from_utf8_lossy(&cb_staged.stderr);
    assert!(
        !cb_staged.status.success()
            && cb_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && cb_err.contains("failed to parse base design/tokens/shared-parts.json"),
        "corrupt base JSON must fail closed on --staged:\n{cb_err}"
    );
    run_git_cmd(corrupt_base_repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(
        corrupt_base_repo.path(),
        &["commit", "-q", "-m", "fix-base"],
    );
    let cb_base = run_ds_registry_cli(corrupt_base_repo.path(), &["--base", "main"], &[]);
    let cb_base_err = String::from_utf8_lossy(&cb_base.stderr);
    assert!(
        !cb_base.status.success()
            && cb_base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && cb_base_err.contains("failed to parse base design/tokens/shared-parts.json"),
        "corrupt base JSON must fail closed on --base main:\n{cb_base_err}"
    );

    let mv_repo = init_ds_registry_repo("renamed-manifest", base_manifest);
    run_git_cmd(
        mv_repo.path(),
        &[
            "mv",
            af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST,
            "design/tokens/shared-parts-renamed.json",
        ],
    );
    let mv_out = run_ds_registry_cli(mv_repo.path(), &["--staged"], &[]);
    let mv_err = String::from_utf8_lossy(&mv_out.stderr);
    assert!(
        !mv_out.status.success()
            && mv_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && mv_err.contains("may not be deleted, renamed"),
        "renaming manifest must fail:\n{mv_err}"
    );
    run_git_cmd(mv_repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(mv_repo.path(), &["commit", "-q", "-m", "rename"]);
    let mv_base_out = run_ds_registry_cli(mv_repo.path(), &["--base", "main"], &[]);
    let mv_base_err = String::from_utf8_lossy(&mv_base_out.stderr);
    assert!(
        !mv_base_out.status.success()
            && mv_base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && mv_base_err.contains("may not be deleted, renamed"),
        "renaming manifest on --base main must fail:\n{mv_base_err}"
    );

    let del_repo = init_ds_registry_repo("deleted-manifest", base_manifest);
    run_git_cmd(
        del_repo.path(),
        &["rm", "-q", af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST],
    );
    let del_out = run_ds_registry_cli(del_repo.path(), &["--staged"], &[]);
    let del_err = String::from_utf8_lossy(&del_out.stderr);
    assert!(
        !del_out.status.success()
            && del_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && del_err.contains("may not be deleted"),
        "deleting manifest must fail:\n{del_err}"
    );
    run_git_cmd(del_repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(del_repo.path(), &["commit", "-q", "-m", "delete"]);
    let del_base_out = run_ds_registry_cli(del_repo.path(), &["--base", "main"], &[]);
    let del_base_err = String::from_utf8_lossy(&del_base_out.stderr);
    assert!(
        !del_base_out.status.success()
            && del_base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && del_base_err.contains("may not be deleted"),
        "deleting manifest on --base main must fail:\n{del_base_err}"
    );
}

#[test]
fn shared_parts_registry_allows_growth_and_strengthening_on_staged_and_base() {
    let base_manifest = r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
        }
      }
    },
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/nara"]
        }
      }
    }
  ]
}"#;
    let strengthened_manifest = r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/nara/nara-ask.tsx"]
        }
      }
    },
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": []
        },
        "gpui": {
          "canonical_path": "experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs",
          "symbol": "brand_logo_with_ring",
          "search_roots": ["experiments/desk-gpui/crates"],
          "exclude_prefixes": ["experiments/desk-gpui/crates/desk-ui-kit"]
        }
      }
    },
    {
      "id": "turn_jump_rail",
      "label": "Turn Jump Rail",
      "forbidden_suffixes": ["TurnJumpRail"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/turn-jump-rail.tsx",
          "symbol": "TurnJumpRail",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": ["app/apps/web/src/components/ui/turn-jump-rail.tsx"]
        }
      }
    }
  ]
}"#;

    let repo = init_ds_registry_repo("strengthened", base_manifest);
    repo.write(
        "experiments/desk-gpui/crates/desk-ui-kit/src/icons.rs",
        "pub fn brand_logo_with_ring() {}\n",
    );
    repo.write(
        "experiments/desk-gpui/crates/desk-gpui/src/header.rs",
        "pub fn draw() { brand_logo_with_ring(); }\n",
    );
    repo.write(
        "app/apps/web/src/components/ui/turn-jump-rail.tsx",
        "export function TurnJumpRail() { return null; }\n",
    );
    repo.write(
        "app/apps/web/src/components/shell/header.tsx",
        "import { BrandLogo } from \"../ui/brand-logo\";\nimport { AskCardSurface } from \"../nara/nara-ask\";\nimport { TurnJumpRail } from \"../ui/turn-jump-rail\";\nexport const Header = () => <><BrandLogo /><AskCardSurface /><TurnJumpRail /></>;\n",
    );
    repo.write(
        af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST,
        strengthened_manifest,
    );
    run_git_cmd(repo.path(), &["add", "-A"]);

    let staged_out = run_ds_registry_cli(repo.path(), &["--staged"], &[]);
    let staged_err = String::from_utf8_lossy(&staged_out.stderr);
    assert!(
        staged_out.status.success(),
        "valid strengthening on --staged must pass, got:\n{staged_err}"
    );

    run_git_cmd(repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(repo.path(), &["commit", "-q", "-m", "strengthen"]);
    let base_out = run_ds_registry_cli(repo.path(), &["--base", "main"], &[]);
    let base_err = String::from_utf8_lossy(&base_out.stderr);
    assert!(
        !base_err.contains(af_adr_lint::rules::DS_SHARED_PARTS_RULE)
            && !base_err.contains(af_adr_lint::rules::DS_PART_MOUNTED_RULE),
        "valid strengthening on --base main must have zero DS violations, got:\n{base_err}"
    );
    for line in base_err.lines() {
        assert!(
            line.starts_with("[ADR-0029-VERTICAL-SLICE-DOD]") || line.starts_with("af-adr-lint: "),
            "unexpected violation on valid strengthening --base main: {line}"
        );
    }

    let manifest_only_repo = init_ds_registry_repo("strengthened-manifest-only", base_manifest);
    let manifest_only_next = r#"{
  "schema": "agentflow.design.shared-parts.v1",
  "parts": [
    {
      "id": "ask_card",
      "label": "Ask Card",
      "forbidden_suffixes": ["AskCard", "ask_card"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/nara/nara-ask.tsx",
          "symbol": "AskCardSurface",
          "search_roots": ["app/apps/web/src", "app/apps/web/shared"],
          "exclude_prefixes": ["app/apps/web/src/components/nara/nara-ask.tsx"]
        }
      }
    },
    {
      "id": "brand_logo",
      "label": "Brand Logo",
      "forbidden_suffixes": ["BrandLogo"],
      "platforms": {
        "web": {
          "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
          "symbol": "BrandLogo",
          "search_roots": ["app/apps/web/src"],
          "exclude_prefixes": []
        }
      }
    }
  ]
}"#;
    manifest_only_repo.write(
        af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST,
        manifest_only_next,
    );
    run_git_cmd(
        manifest_only_repo.path(),
        &["add", af_adr_lint::rules::DS_SHARED_PARTS_MANIFEST],
    );
    let mo_staged = run_ds_registry_cli(manifest_only_repo.path(), &["--staged"], &[]);
    assert!(
        mo_staged.status.success(),
        "manifest-only strengthening on --staged must succeed, got:\n{}",
        String::from_utf8_lossy(&mo_staged.stderr)
    );
    run_git_cmd(manifest_only_repo.path(), &["checkout", "-q", "-b", "feat"]);
    run_git_cmd(
        manifest_only_repo.path(),
        &["commit", "-q", "-m", "strengthen"],
    );
    let mo_base = run_ds_registry_cli(manifest_only_repo.path(), &["--base", "main"], &[]);
    assert!(
        mo_base.status.success(),
        "manifest-only strengthening on --base main must succeed, got:\n{}",
        String::from_utf8_lossy(&mo_base.stderr)
    );
}
