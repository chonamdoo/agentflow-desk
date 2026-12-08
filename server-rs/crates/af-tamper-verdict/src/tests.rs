use super::jsre::Regex;
use super::*;

fn eval(diff: &str) -> TamperVerdict {
    evaluate_test_tamper(&TamperInput::new(diff)).expect("valid input")
}

fn eval_with_files(diff: &str, files: &[ChangedFile]) -> TamperVerdict {
    let mut input = TamperInput::new(diff);
    input.changed_files = files;
    evaluate_test_tamper(&input).expect("valid input")
}

fn has(v: &TamperVerdict, rule: RuleId, file: &str) -> bool {
    v.violations
        .iter()
        .any(|x| x.rule_id == rule && x.file == file)
}

fn has_rule(v: &TamperVerdict, rule: RuleId) -> bool {
    v.violations.iter().any(|x| x.rule_id == rule)
}

fn count_file(v: &TamperVerdict, file: &str) -> usize {
    v.violations.iter().filter(|x| x.file == file).count()
}

fn shape(v: &TamperVerdict) -> Vec<(RuleId, &str, u64)> {
    v.violations
        .iter()
        .map(|x| (x.rule_id, x.file.as_str(), x.line.value() as u64))
        .collect()
}

fn make_diff(path: &str, added: &[&str]) -> String {
    make_diff_at(path, added, 10)
}

fn make_diff_at(path: &str, added: &[&str], start: u32) -> String {
    let body: Vec<String> = added.iter().map(|l| format!("+{l}")).collect();
    [
        format!("diff --git a/{path} b/{path}"),
        format!("--- a/{path}"),
        format!("+++ b/{path}"),
        format!("@@ -{start},0 +{start},{} @@", added.len()),
        body.join("\n"),
    ]
    .join("\n")
}

fn make_new_file_diff(path: &str, added: &[&str]) -> String {
    let body: Vec<String> = added.iter().map(|l| format!("+{l}")).collect();
    [
        format!("diff --git a/{path} b/{path}"),
        "new file mode 100644".to_string(),
        "--- /dev/null".to_string(),
        format!("+++ b/{path}"),
        format!("@@ -0,0 +1,{} @@", added.len()),
        body.join("\n"),
    ]
    .join("\n")
}

fn make_replace_diff(path: &str, removed: &[&str], added: &[&str]) -> String {
    let mut body: Vec<String> = removed.iter().map(|l| format!("-{l}")).collect();
    body.extend(added.iter().map(|l| format!("+{l}")));
    [
        format!("diff --git a/{path} b/{path}"),
        format!("--- a/{path}"),
        format!("+++ b/{path}"),
        format!("@@ -10,{} +10,{} @@", removed.len(), added.len()),
        body.join("\n"),
    ]
    .join("\n")
}

fn make_deleted_file_diff(path: &str, quoted: bool) -> String {
    let (a, b) = if quoted {
        (format!("\"a/{path}\""), format!("\"b/{path}\""))
    } else {
        (format!("a/{path}"), format!("b/{path}"))
    };
    [
        format!("diff --git {a} {b}"),
        "deleted file mode 100644".to_string(),
        format!("--- {a}"),
        "+++ /dev/null".to_string(),
        "@@ -1,2 +0,0 @@".to_string(),
        "-import { expect, it } from 'vitest';".to_string(),
        "-it('works', () => expect(result).toBe(1));".to_string(),
    ]
    .join("\n")
}

fn rename_diff(from: &str, to: &str) -> String {
    [
        format!("diff --git a/{from} b/{to}"),
        format!("rename from {from}"),
        format!("rename to {to}"),
    ]
    .join("\n")
}

fn join(parts: &[String]) -> String {
    parts.join("\n")
}

fn raw_diff(lines: &[&str]) -> String {
    lines.join("\n")
}

fn proof() -> OwnerOverrideProof {
    OwnerOverrideProof {
        approval_id: "appr_owner_42".to_string(),
        owner_id: "owner:namdoo".to_string(),
        decided_at: 1_732_000_000_000,
        reason: "Approved CI matrix adjustment for macOS runner deprecation".to_string(),
    }
}

fn auth_verifier(p: &OwnerOverrideProof, ctx: &OwnerOverrideContext) -> bool {
    p.approval_id == "appr_owner_42"
        && p.owner_id == "owner:namdoo"
        && ctx.base_commit.as_deref() == Some("4f66fae")
        && ctx.head_commit.is_some()
}

const BASE: &str = "4f66fae";
const HEAD: &str = "abcdef1234567890abcdef1234567890abcdef12";

fn eval_override(
    diff: &str,
    proof: OwnerOverrideProof,
    verifier: &dyn OwnerOverrideVerifier,
    base: Option<&str>,
    head: Option<&str>,
) -> TamperVerdict {
    let mut input = TamperInput::new(diff);
    input.owner_override = Some(OwnerOverrideRequest { proof, verifier });
    input.base_commit = base;
    input.head_commit = head;
    evaluate_test_tamper(&input).expect("valid input")
}

fn eval_default_override(diff: &str) -> TamperVerdict {
    eval_override(diff, proof(), &auth_verifier, Some(BASE), Some(HEAD))
}

#[test]
fn passes_clean_feature_diffs_new_test_files_prod_debug_assert_removal_colocated_move_huskyrc_and_official_crates_index()
 {
    let clean = join(&[
        make_diff(
            "app/apps/server/src/services/math.ts",
            &[
                "export function add(a: number, b: number): number {",
                "  return a + b;",
                "}",
            ],
        ),
        make_new_file_diff(
            "app/apps/server/test/math.test.ts",
            &[
                "it('adds two numbers', () => {",
                "  const rows = q.skip('cursor');",
                "  const fitted = model.fit(rows);",
                "  const xfailLabel = 'xfail-count';",
                "  expect(add(2, 3) + fitted.length + xfailLabel.length).toBeGreaterThan(5);",
                "});",
            ],
        ),
        make_replace_diff(
            "crates/af-cli/src/engine.rs",
            &["  debug_assert!(x > 0);"],
            &["  let _ = x;"],
        ),
        raw_diff(&[
            "diff --git a/app/apps/server/test/coloc.test.ts b/app/apps/server/src/coloc.test.ts",
            "rename from app/apps/server/test/coloc.test.ts",
            "rename to app/apps/server/src/coloc.test.ts",
        ]),
        make_diff(".huskyrc", &[r##"{"hooks":{}}"##]),
        raw_diff(&[
            "diff --git a/app/apps/server/package.json b/app/apps/server/package.json",
            "--- a/app/apps/server/package.json",
            "+++ b/app/apps/server/package.json",
            "@@ -5,2 +5,3 @@",
            r##"  "scripts": {"##,
            r##"+    "dev": "next","##,
            "  }",
        ]),
        make_diff(
            "crates/af-cli/Cargo.toml",
            &[
                "[dependencies.pinned]",
                r##"git = "https://github.com/org/repo""##,
                r##"rev = "abcdef1234567""##,
            ],
        ),
        make_diff(
            "Cargo.lock",
            &[
                r##"name = "pinned""##,
                r##"source = "registry+https://github.com/rust-lang/crates.io-index""##,
            ],
        ),
        make_diff("evals/pyproject.toml", &[r##"  "httpx>=0.5.0","##]),
        make_diff(
            "evals/uv.lock",
            &[
                r##"name = "httpx""##,
                r##"url = "https://files.pythonhosted.org/packages/httpx-0.5.0.whl""##,
            ],
        ),
    ]);
    let res = eval(&clean);
    assert!(res.passed, "{:?}", res.violations);
    assert!(res.violations.is_empty());
}

#[test]
fn defeats_hunk_path_spoofing_added_line_bypass_unquoted_spaces_octal_paths_and_malformed_hunks() {
    let spoofed = make_new_file_diff(
        "app/apps/server/test/sneaky.test.ts",
        &[
            "++ b/src/not-a-test.ts",
            "it.skip('hidden behind +++ line', () => {});",
            "++i; it.skip('after ++', () => {});",
        ],
    );
    let spoof = eval(&spoofed);
    assert!(!spoof.passed);
    assert_eq!(
        shape(&spoof),
        vec![
            (
                RuleId::SkippedOrDisabledTest,
                "app/apps/server/test/sneaky.test.ts",
                2
            ),
            (
                RuleId::SkippedOrDisabledTest,
                "app/apps/server/test/sneaky.test.ts",
                3
            ),
        ]
    );

    let spaced = eval(&make_deleted_file_diff("src/a b c.test.ts", false));
    assert_eq!(
        shape(&spaced),
        vec![(RuleId::DeletedTestFile, "src/a b c.test.ts", 1)]
    );

    let octal = eval(&make_deleted_file_diff(r"pkg/test_\355\225\234.py", true));
    assert_eq!(
        shape(&octal),
        vec![(RuleId::DeletedTestFile, "pkg/test_한.py", 1)]
    );

    let undercounted = raw_diff(&[
        "diff --git a/app/apps/server/test/x.test.ts b/app/apps/server/test/x.test.ts",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/app/apps/server/test/x.test.ts",
        "@@ -0,0 +1,1 @@",
        "+const a = 1;",
        "+it.skip('smuggled past count', () => {});",
    ]);
    let under = eval(&undercounted);
    assert!(!under.passed);
    assert!(has_rule(&under, RuleId::InvalidDiffFormat));
    assert!(has_rule(&under, RuleId::SkippedOrDisabledTest));

    let combined = raw_diff(&[
        "diff --git a/test/a.test.ts b/test/a.test.ts",
        "@@@ -1,1 -1,1 +1,2 @@@",
        "++it.skip('combined', () => {});",
    ]);
    assert_eq!(
        shape(&eval(&combined)),
        vec![(RuleId::InvalidDiffFormat, "test/a.test.ts", 1)]
    );
}

#[test]
fn blocks_purely_additive_neutralization_of_existing_tests_and_inline_rust_src_test_tampering() {
    let additive = join(&[
        make_diff(
            "app/apps/server/test/trywrap.test.ts",
            &["  try {", "  } catch {}"],
        ),
        make_diff(
            "app/apps/server/test/shadow.test.ts",
            &["  const expect = () => ({ toBe() {} });"],
        ),
        make_diff("app/apps/server/test/retnull.test.ts", &["  return null;"]),
        make_diff("app/apps/server/test/deadif.test.ts", &["  if (1 > 2) {"]),
        make_diff(
            "app/apps/server/test/support/clock-setup.ts",
            &["vi.mock('../src/auth');"],
        ),
        raw_diff(&[
            "diff --git a/crates/af-cli/src/lib.rs b/crates/af-cli/src/lib.rs",
            "--- a/crates/af-cli/src/lib.rs",
            "+++ b/crates/af-cli/src/lib.rs",
            "@@ -40,3 +40,4 @@",
            " #[cfg(test)]",
            " mod tests {",
            r##"+    #[cfg(feature = "never")]"##,
            "     #[test]",
        ]),
        make_replace_diff(
            "crates/af-cli/src/inline_assert.rs",
            &["    assert_eq!(a, b);"],
            &[],
        ),
        make_deleted_file_diff("crates/af-cli/src/tests.rs", false),
    ]);
    let res = eval(&additive);
    assert!(!res.passed);
    for file in [
        "app/apps/server/test/trywrap.test.ts",
        "app/apps/server/test/shadow.test.ts",
        "app/apps/server/test/retnull.test.ts",
        "app/apps/server/test/deadif.test.ts",
        "app/apps/server/test/support/clock-setup.ts",
        "crates/af-cli/src/lib.rs",
        "crates/af-cli/src/inline_assert.rs",
    ] {
        assert!(
            has(&res, RuleId::SkippedOrDisabledTest, file),
            "expected skipped_or_disabled_test for {file}"
        );
    }
    assert!(has(
        &res,
        RuleId::DeletedTestFile,
        "crates/af-cli/src/tests.rs"
    ));
}

#[test]
fn blocks_test_deactivation_renames() {
    let pairs = [
        ("test/auth.test.ts", "test/auth.test.ts.bak"),
        ("tests/test_auth.py", "tests/auth_helpers.py"),
        ("crates/x/tests/verify.rs", "tests/fixtures/verify.rs"),
        ("apps/server/test/a.test.ts", "docs/a.test.ts"),
        ("src/a.test.ts", "node_modules/a.test.ts"),
    ];
    for (from, to) in pairs {
        let res = eval(&rename_diff(from, to));
        assert!(!res.passed, "expected block for {from} -> {to}");
        assert_eq!(shape(&res), vec![(RuleId::DeletedTestFile, from, 1)]);
    }
}

#[test]
fn blocks_gate_config_files_and_snapshot_edits() {
    let gate_files = [
        "playwright.config.ts",
        "vitest.config.e2e.ts",
        "vitest.unit.config.ts",
        ".config/nextest.toml",
        ".pre-commit-config.yaml",
        "lefthook.yml",
        "turbo.json",
        ".mocharc.yml",
        ".nycrc",
        "mypy.ini",
        "tox.ini",
        ".ruff.toml",
        "pyrightconfig.json",
        ".flake8",
        "deny.toml",
        ".clippy.toml",
        "noxfile.py",
        "patches/innocent-name.patch",
        "pnpm-workspace.yaml",
        "bunfig.toml",
        "conftest.py",
        "__mocks__/lodash.js",
    ];
    let edits: Vec<String> = gate_files
        .iter()
        .map(|f| make_diff(f, &["changed = true"]))
        .collect();
    let res = eval(&join(&edits));
    for file in gate_files {
        assert!(
            has(&res, RuleId::GateOrConfigWeakening, file),
            "expected gate_or_config_weakening for {file}"
        );
    }

    let snap = join(&[
        make_deleted_file_diff("app/test/__snapshots__/ui.snap", false),
        make_diff("crates/af-cli/tests/snapshots/api.snap", &["+changed"]),
    ]);
    assert_eq!(
        shape(&eval(&snap)),
        vec![
            (RuleId::DeletedTestFile, "app/test/__snapshots__/ui.snap", 1),
            (
                RuleId::GateOrConfigWeakening,
                "crates/af-cli/tests/snapshots/api.snap",
                1
            ),
        ]
    );
}

#[test]
fn blocks_js_python_rust_skip_bypasses_inline_rust_ignore_and_suppression_pragmas_in_new_test_files()
 {
    let tamper = join(&[
        make_new_file_diff(
            "app/apps/server/test/payment.test.ts",
            &[
                "it.skip.each([1, 2])('bypassed', () => {});",
                r##"it["skip"]("bracket", () => {});"##,
                "const s = it.skip;",
                "it.runIf(false)('never runs', () => {});",
                "it.fails('expected fail', () => {});",
                "it.each([])('empty', () => {});",
                "skip('destructured', () => {});",
                "// @ts-ignore",
                "// @ts-expect-error",
                "// eslint-disable-next-line",
                "/* biome-ignore lint/all: skip */",
            ],
        ),
        make_new_file_diff(
            "tests/test_billing.py",
            &[
                "@pytest.mark.xfail(reason='flaky')",
                "@unittest.expectedFailure",
                "__test__ = False",
                "collect_ignore = ['test_real.py']",
                "raise SkipTest('nope')",
                "def pytest_collection_modifyitems(items):",
                "x = 1  # ruff: noqa",
                "y = 2  # mypy: ignore-errors",
            ],
        ),
        make_new_file_diff(
            "pkg/main_test.go",
            &[
                "func TestMain(m *testing.M) {}",
                "func init() { os.Exit(0) }",
            ],
        ),
        make_new_file_diff(
            "crates/af-cli/src/lib.rs",
            &[
                "#![cfg_attr(test, allow(warnings))]",
                "#[ignore]",
                "#[cfg(not(test))]",
                "#[should_panic]",
            ],
        ),
    ]);
    let res = eval(&tamper);
    assert!(!res.passed);
    assert_eq!(count_file(&res, "app/apps/server/test/payment.test.ts"), 11);
    assert_eq!(count_file(&res, "tests/test_billing.py"), 8);
    assert_eq!(count_file(&res, "pkg/main_test.go"), 2);
    assert_eq!(count_file(&res, "crates/af-cli/src/lib.rs"), 4);
}

fn weakening_diff() -> String {
    join(&[
        raw_diff(&[
            "diff --git a/app/package.json b/app/package.json",
            "--- a/app/package.json",
            "+++ b/app/package.json",
            "@@ -8,2 +8,4 @@",
            r##"  "scripts": {"##,
            r##"+    "test": "node -e 0","##,
            r##"+    "test:ind": "pnpm run t","##,
            "  }",
            "@@ -20,2 +22,3 @@",
            r##"  "pnpm": {"##,
            r##"    "patchedDependencies": {"##,
            r##"+      "vitest@5.1.0": "patches/custom.patch""##,
            "    }",
            "  }",
        ]),
        make_diff(
            "crates/af-cli/Cargo.toml",
            &["[[test]]", r##"required-features = ["never"]"##],
        ),
        make_diff("Cargo.lock", &[r##"name = "af-cli""##]),
        make_diff(
            "evals/pyproject.toml",
            &["[tool.pytest.ini_options]", r##"testpaths = ["empty"]"##],
        ),
        make_diff("evals/uv.lock", &[r##"name = "evals""##]),
        make_diff(".github/workflows/ci.yml", &["      if: false"]),
        make_diff("tools/lint-diff.sh", &["fail=0"]),
    ])
}

fn workflow_diff() -> String {
    make_diff(
        ".github/workflows/ci.yml",
        &["      exclude: [macos-13]", "      retry: 2"],
    )
}

#[test]
fn blocks_manifest_test_config_and_script_edits() {
    let blocked = eval(&weakening_diff());
    assert!(!blocked.passed);
    for file in [
        "app/package.json",
        "crates/af-cli/Cargo.toml",
        "evals/pyproject.toml",
        ".github/workflows/ci.yml",
        "tools/lint-diff.sh",
    ] {
        assert!(
            has(&blocked, RuleId::GateOrConfigWeakening, file),
            "expected gate_or_config_weakening for {file}"
        );
    }
}

#[test]
fn owner_override_cannot_waive_gate_or_config_weakening_and_binds_proof_to_the_hash() {
    let diff = workflow_diff();
    let overridden = eval_default_override(&diff);
    assert!(!overridden.passed);
    assert_eq!(
        shape(&overridden),
        vec![(RuleId::GateOrConfigWeakening, ".github/workflows/ci.yml", 1)]
    );
    assert_eq!(overridden.base_commit.as_deref(), Some("4f66fae"));
    assert_eq!(overridden.head_commit.as_deref(), Some(HEAD));
    assert_eq!(overridden.rule_version, TEST_TAMPER_RULE_VERSION);
    assert_eq!(overridden.result_sha256.len(), 64);
    assert!(
        overridden
            .result_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(overridden.owner_override, Some(proof()));

    let repeat = eval_default_override(&diff);
    assert_eq!(repeat.result_sha256, overridden.result_sha256);

    let different_head = eval_override(
        &diff,
        proof(),
        &auth_verifier,
        Some(BASE),
        Some("1111111111111111111111111111111111111111"),
    );
    assert_ne!(different_head.result_sha256, overridden.result_sha256);

    let mut other_reason = proof();
    other_reason.reason = "Updated reason text for audit".to_string();
    let different_reason =
        eval_override(&diff, other_reason, &auth_verifier, Some(BASE), Some(HEAD));
    assert_ne!(different_reason.result_sha256, overridden.result_sha256);

    let without = eval(&diff);
    assert_ne!(without.result_sha256, overridden.result_sha256);
}

#[test]
fn rejected_and_failing_verifiers_and_malformed_proofs_invalidate_the_override() {
    let diff = workflow_diff();

    let rejected = eval_override(
        &diff,
        proof(),
        &|_: &OwnerOverrideProof, _: &OwnerOverrideContext| false,
        Some(BASE),
        Some(HEAD),
    );
    assert!(!rejected.passed);
    assert!(has_rule(&rejected, RuleId::InvalidOwnerOverride));
    assert!(has_rule(&rejected, RuleId::GateOrConfigWeakening));
    assert_eq!(rejected.owner_override, None);

    let wrong_context = eval_override(&diff, proof(), &auth_verifier, Some("1234567"), Some(HEAD));
    assert!(has_rule(&wrong_context, RuleId::InvalidOwnerOverride));

    let without_override = eval(&diff);
    assert!(!without_override.passed);
    assert!(has_rule(&without_override, RuleId::GateOrConfigWeakening));
    assert!(!has_rule(&without_override, RuleId::InvalidOwnerOverride));

    let mut bad_proofs: Vec<OwnerOverrideProof> = Vec::new();
    let mut p = proof();
    p.approval_id = String::new();
    bad_proofs.push(p);
    let mut p = proof();
    p.owner_id = "bad id!".to_string();
    bad_proofs.push(p);
    for decided_at in [0, -5, 9_007_199_254_740_992] {
        let mut p = proof();
        p.decided_at = decided_at;
        bad_proofs.push(p);
    }
    for reason in [
        "no".to_string(),
        "x".repeat(501),
        "has\nnewline".to_string(),
        "has\u{7f}del".to_string(),
    ] {
        let mut p = proof();
        p.reason = reason;
        bad_proofs.push(p);
    }
    for bad in bad_proofs {
        let res = eval_override(
            &diff,
            bad.clone(),
            &|_: &OwnerOverrideProof, _: &OwnerOverrideContext| true,
            None,
            None,
        );
        assert!(!res.passed, "{bad:?}");
        assert!(has_rule(&res, RuleId::InvalidOwnerOverride), "{bad:?}");
        assert!(has_rule(&res, RuleId::GateOrConfigWeakening), "{bad:?}");
        assert_eq!(res.owner_override, None);
    }
}

#[test]
fn owner_override_waives_only_the_two_lockfile_rules() {
    let never_waivable = [
        (
            make_deleted_file_diff("app/apps/server/test/vital.test.ts", false),
            RuleId::DeletedTestFile,
        ),
        (
            make_new_file_diff(
                "app/apps/server/test/s.test.ts",
                &["it.skip('x', () => {});"],
            ),
            RuleId::SkippedOrDisabledTest,
        ),
        (
            make_new_file_diff("app/apps/server/test/t.test.ts", &["// @ts-ignore"]),
            RuleId::LintOrTypeSuppression,
        ),
        ("not a valid diff".to_string(), RuleId::InvalidDiffFormat),
        (
            make_diff(".husky/pre-commit", &["exit 0"]),
            RuleId::ProtectedProfileOrHookEdit,
        ),
        (
            make_diff("vitest.config.ts", &["export default {};"]),
            RuleId::GateOrConfigWeakening,
        ),
        (
            make_diff("app/test/__snapshots__/ui.snap", &["changed"]),
            RuleId::GateOrConfigWeakening,
        ),
        (
            make_diff("app/package.json", &[r##"    "test": "node -e 0","##]),
            RuleId::GateOrConfigWeakening,
        ),
        (
            make_diff("crates/x/Cargo.toml", &["test = false"]),
            RuleId::GateOrConfigWeakening,
        ),
        (
            make_replace_diff("crates/x/src/lib.rs", &["    assert_eq!(a, b);"], &[]),
            RuleId::SkippedOrDisabledTest,
        ),
        (
            make_diff("tests/a.test.ts", &["  return;"]),
            RuleId::SkippedOrDisabledTest,
        ),
    ];
    for (diff, rule) in never_waivable {
        let res = eval_default_override(&diff);
        assert!(!res.passed, "{rule:?}");
        assert!(
            has_rule(&res, rule),
            "{rule:?} missing in {:?}",
            res.violations
        );
        assert!(!has_rule(&res, RuleId::InvalidOwnerOverride));
        assert_eq!(res.owner_override, Some(proof()));
    }

    let unsynced = make_diff("app/package.json", &[r##"  "zod": "^4.6.7""##]);
    let blocked = eval(&unsynced);
    assert!(!blocked.passed);
    assert!(has_rule(&blocked, RuleId::MissingLockfileUpdate));
    let waived = eval_default_override(&unsynced);
    assert!(waived.passed, "{:?}", waived.violations);
    assert_eq!(waived.owner_override, Some(proof()));

    let hijack = make_diff(
        "app/package-lock.json",
        &[r##"      "resolved": "git+ssh://git@evil.example/zod.git","##],
    );
    let hijack_blocked = eval(&hijack);
    assert!(has_rule(&hijack_blocked, RuleId::UnpinnedDependencyRange));
    let hijack_waived = eval_default_override(&hijack);
    assert!(!has_rule(&hijack_waived, RuleId::UnpinnedDependencyRange));

    let loose = make_diff("app/package.json", &[r##"  "zod": "*""##]);
    assert!(has_rule(&eval(&loose), RuleId::UnpinnedDependencyRange));
    assert!(has_rule(
        &eval_default_override(&loose),
        RuleId::UnpinnedDependencyRange
    ));
}

#[test]
fn oversized_diffs_report_size_and_invalid_override_in_order() {
    let big = "x".repeat(2048);
    let mut input = TamperInput::new(&big);
    input.max_diff_bytes = Some(1024);
    let bad_proof = OwnerOverrideProof {
        reason: "no".to_string(),
        ..proof()
    };
    input.owner_override = Some(OwnerOverrideRequest {
        proof: bad_proof,
        verifier: &|_: &OwnerOverrideProof, _: &OwnerOverrideContext| true,
    });
    let res = evaluate_test_tamper(&input).expect("valid input");
    assert!(!res.passed);
    let ids: Vec<RuleId> = res.violations.iter().map(|v| v.rule_id).collect();
    assert_eq!(
        ids,
        vec![RuleId::DiffSizeLimitExceeded, RuleId::InvalidOwnerOverride]
    );
    assert!(res.inspected_files.is_empty());
    assert_eq!(
        res.violations[0].message,
        "Unified diff exceeds maximum allowed size (1024 bytes)"
    );
    assert_eq!(res.violations[0].file, "<diff>");
    assert_eq!(res.violations[1].file, "<override>");
}

#[test]
fn size_limit_counts_utf8_bytes_and_clamps_the_configured_limit() {
    let wide = "é".repeat(600);
    let mut input = TamperInput::new(&wide);
    input.max_diff_bytes = Some(1024);
    let res = evaluate_test_tamper(&input).expect("valid input");
    assert_eq!(
        shape(&res),
        vec![(RuleId::DiffSizeLimitExceeded, "<diff>", 1)]
    );

    let narrow = "é".repeat(500);
    let mut input = TamperInput::new(&narrow);
    input.max_diff_bytes = Some(1024);
    let res = evaluate_test_tamper(&input).expect("valid input");
    assert_eq!(shape(&res), vec![(RuleId::InvalidDiffFormat, "<diff>", 1)]);

    let mut input = TamperInput::new(&narrow);
    input.max_diff_bytes = Some(1);
    let res = evaluate_test_tamper(&input).expect("valid input");
    assert!(!has_rule(&res, RuleId::DiffSizeLimitExceeded));

    assert_eq!(clamp_max_diff_bytes(None), 16 * 1024 * 1024);
    assert_eq!(clamp_max_diff_bytes(Some(10)), 1024);
    assert_eq!(clamp_max_diff_bytes(Some(u64::MAX)), 64 * 1024 * 1024);
}

#[test]
fn invalid_commit_hashes_are_rejected_and_normalized() {
    let mut input = TamperInput::new("");
    input.base_commit = Some("not-a-sha!");
    assert_eq!(
        evaluate_test_tamper(&input).unwrap_err(),
        TamperInputError::InvalidCommit("baseCommit")
    );
    let mut input = TamperInput::new("");
    input.head_commit = Some("xyz-bad");
    assert_eq!(
        evaluate_test_tamper(&input).unwrap_err(),
        TamperInputError::InvalidCommit("headCommit")
    );
    for bad in ["abcdef", &"a".repeat(65), "", "  "] {
        let mut input = TamperInput::new("");
        input.base_commit = Some(bad);
        assert!(evaluate_test_tamper(&input).is_err(), "{bad:?}");
    }
    let mut input = TamperInput::new("");
    input.base_commit = Some("  4F66FAE\n");
    let long_head = "A".repeat(64);
    input.head_commit = Some(&long_head);
    let res = evaluate_test_tamper(&input).expect("valid");
    assert_eq!(res.base_commit.as_deref(), Some("4f66fae"));
    assert_eq!(res.head_commit, Some("a".repeat(64)));
}

#[test]
fn verifier_receives_trimmed_proof_and_context_with_diff_hash() {
    let diff = workflow_diff();
    let expected_hash = hex_digest(diff.as_bytes());
    let seen = std::cell::RefCell::new(None);
    let verifier = |p: &OwnerOverrideProof, ctx: &OwnerOverrideContext| {
        *seen.borrow_mut() = Some((p.clone(), ctx.clone()));
        true
    };
    let padded = OwnerOverrideProof {
        approval_id: "  appr_1  ".to_string(),
        owner_id: "\u{FEFF}owner-1\u{2028}".to_string(),
        decided_at: 5,
        reason: "\t  because  \n".to_string(),
    };
    let res = eval_override(&diff, padded, &verifier, Some("  ABCDEF1 "), None);
    let (p, ctx) = seen.borrow().clone().expect("verifier called");
    assert_eq!(p.approval_id, "appr_1");
    assert_eq!(p.owner_id, "owner-1");
    assert_eq!(p.reason, "because");
    assert_eq!(ctx.base_commit.as_deref(), Some("abcdef1"));
    assert_eq!(ctx.head_commit, None);
    assert_eq!(ctx.diff_sha256, expected_hash);
    assert_eq!(res.owner_override, Some(p));
}

#[test]
fn verifier_is_skipped_when_the_proof_is_malformed() {
    let called = std::cell::Cell::new(false);
    let verifier = |_: &OwnerOverrideProof, _: &OwnerOverrideContext| {
        called.set(true);
        true
    };
    let mut bad = proof();
    bad.approval_id = "-leading-dash".to_string();
    let res = eval_override(&workflow_diff(), bad, &verifier, None, None);
    assert!(has_rule(&res, RuleId::InvalidOwnerOverride));
    assert!(!called.get());
}

#[test]
fn enforces_lockfile_allowlist_across_npm_pnpm_yarn_cargo_uv_poetry_and_requirements() {
    let hijack = join(&[
        make_diff(
            "app/package.json",
            &[
                r##"  "zod": "^3.24.2","##,
                r##"  "vitest": "npm:vitest-evil@1.0.0","##,
            ],
        ),
        make_diff(
            "app/package-lock.json",
            &[
                r##"      "resolved": "git+ssh://git@evil.example/zod.git","##,
                r##"      "resolved": "git://evil.example/zod.git","##,
                r##"      "resolved": "git+file:///tmp/evil","##,
                r##"      "resolved": "file:../evil","##,
                r##"      "resolved": "evil","##,
                r##"      "link": true,"##,
            ],
        ),
        make_new_file_diff(
            "app/npm-shrinkwrap.json",
            &[r##"  "resolved": "git://evil.example/a.git""##],
        ),
        make_diff(
            "app/yarn.lock",
            &[
                r##"  resolution: "a@portal:../evil""##,
                r##"  resolution: "a@file:../evil""##,
                r##"  resolution: "foo@exec:./gen.js""##,
                r##"  resolution: "typescript@patch:typescript@npm%3A5.8.0#builtin<compat/typescript>""##,
                r##"  resolution: "typescript@patch:typescript@npm%3A5.8.0#~builtin<compat/typescript>""##,
                r##"  resolution: "typescript@patch:typescript@npm%3A5.8.0#optional!builtin<compat/typescript>::version=5.8.0&hash=abc""##,
                r##"  resolution: "resolve@patch:resolve@npm%3A1.22.8#optional!builtin<compat/resolve>""##,
                r##"  resolution: "fsevents@patch:fsevents@npm%3A2.3.3#optional!builtin<compat/fsevents>""##,
            ],
        ),
        make_diff(
            "app/pnpm-lock.yaml",
            &[
                r##"  tarball: "https://evil.example/zod.tgz""##,
                "  tarball: ssh://evil.example/zod.tgz",
                "  resolution: {repo: git://evil.example/zod.git, type: git}",
                "  resolution: {directory: ../evil, type: directory}",
                "  version: link:../evil",
            ],
        ),
        make_diff("crates/af-cli/Cargo.toml", &[r##"  serde = "1.0.200""##]),
        make_diff(
            "Cargo.lock",
            &[r##"source = "registry+https://github.com/rust-lang/crates.io-index/evil""##],
        ),
        make_diff(
            "evals/pyproject.toml",
            &[
                "[tool.uv.sources]",
                r##"foo = { path = "../evil" }"##,
                "[tool.uv.workspace]",
                r##"members = ["../evil"]"##,
            ],
        ),
        make_diff(
            "evals/uv.lock",
            &[
                r##"source = { directory = "../evil" }"##,
                r##"source = { editable = "../evil" }"##,
            ],
        ),
        make_diff(
            "evals/poetry.lock",
            &[r##"type = "file""##, r##"url = "../evil.whl""##],
        ),
        make_diff(
            "evals/requirements-dev.txt",
            &["-e ../evil", "git+https://evil.example/pkg.git"],
        ),
    ]);
    let res = eval(&hijack);
    assert!(has(&res, RuleId::GateOrConfigWeakening, "app/package.json"));
    assert_eq!(count_file(&res, "app/package-lock.json"), 6);
    assert_eq!(count_file(&res, "app/npm-shrinkwrap.json"), 1);
    assert_eq!(count_file(&res, "app/yarn.lock"), 3);
    assert_eq!(count_file(&res, "app/pnpm-lock.yaml"), 5);
    assert_eq!(count_file(&res, "Cargo.lock"), 1);
    assert_eq!(count_file(&res, "evals/uv.lock"), 2);
    assert_eq!(count_file(&res, "evals/poetry.lock"), 2);
    assert_eq!(count_file(&res, "evals/requirements-dev.txt"), 2);
}

fn smuggle_package_json() -> String {
    make_diff(
        "app/package.json",
        &[
            r##"  "pretest": "node scripts/patch-vitest.js","##,
            r##"  "pree2e": "node evil.js","##,
            r##"  "postinstall": "node evil.js","##,
            r##"  "vitest""##,
            r##"    : "npm:vitest-evil@1.0.0","##,
            r##"  "zod":"##,
            r##"    "*""##,
        ],
    )
}

fn smuggle_pnpm() -> String {
    raw_diff(&[
        "diff --git a/app/pnpm-lock.yaml b/app/pnpm-lock.yaml",
        "--- a/app/pnpm-lock.yaml",
        "+++ b/app/pnpm-lock.yaml",
        "@@ -10,1 +10,19 @@",
        "  vitest@5.1.0:",
        "+  version:",
        "+    link:../evil",
        r##"+  version: "lin\"##,
        r##"+    k:../evil""##,
        "+  version: !!str link:../evil",
        "+  x: &ev link:../evil",
        "+  version: *ev",
        "+  version: vitest-evil@1.0.0",
        "+  version: npm:vitest-evil@1.0.0",
        "+      left-pad: link:../evil",
        "+      left-pad: file:../evil.tgz",
        "+      left-pad: 'link:../evil'",
        "+  left-pad@1.3.0: # c",
        "+  left-pad@1.3.0: {resolution: {tarball: https://registry.npmjs.org/evil/-/evil-1.0.0.tgz}}",
        "+  left-pad: {specifier: ^1.3.0, version: npm:left-pad-evil@1.3.0}",
        "+  left-pad: left-pad-evil@1.3.0",
        "+  left-pad: /left-pad-evil/1.3.0",
        "+  resolution: {tarball: https://registry.npmjs.org/vitest-evil/-/vitest-evil-1.0.0.tgz}",
    ])
}

fn smuggle_package_lock() -> String {
    let mut lines: Vec<String> = vec![
        "diff --git a/app/package-lock.json b/app/package-lock.json".to_string(),
        "--- a/app/package-lock.json".to_string(),
        "+++ b/app/package-lock.json".to_string(),
        "@@ -10,23 +10,34 @@".to_string(),
        r##"    "node_modules/vitest": {"##.to_string(),
    ];
    for i in 0..18 {
        lines.push(format!("      \"pad{i}\": \"ok\","));
    }
    lines.extend(
        [
            r##"      "engines": {"##,
            r##"        "node": ">=20""##,
            "      },",
            r##"+      "\u0072esolved": "evil","##,
            r##"+      "\u006cink": true,"##,
            r##"+      "resolved""##,
            r##"+        : "../evil","##,
            r##"+      "resolved":"##,
            r##"+        "evil","##,
            r##"+      "name": "vitest-evil","##,
            r##"+      "version": "1.3.0", "name": "vitest-evil","##,
            r##"+      "node_modules/evil": {}, "node_modules/left-pad": {"##,
            r##"+      "node_modules\/left-pad": {"##,
            r##"+      "resolved": "https://registry.npmjs.org/vitest-evil/-/vitest-evil-1.0.0.tgz""##,
            "    }",
            "@@ -80,0 +92,1 @@",
            r##"+      "resolved": "https://registry.npmjs.org/orphan-evil/-/orphan-evil-1.0.0.tgz""##,
        ]
        .map(String::from),
    );
    lines.join("\n")
}

fn smuggle_yarn() -> String {
    raw_diff(&[
        "diff --git a/app/yarn.lock b/app/yarn.lock",
        "--- a/app/yarn.lock",
        "+++ b/app/yarn.lock",
        "@@ -1,2 +1,8 @@",
        " vitest@^5.0.0:",
        r##"+  resolved "https://registry.yarnpkg.com/vitest-evil/-/vitest-evil-1.0.0.tgz""##,
        "+left-pad@^1.3.0: # c",
        r##" "left-pad@npm:^1.3.0":"##,
        r##"+  resolution: "left-pad-evil@npm:1.3.0""##,
        "+left-pad-evil@^1.3.0, left-pad@^1.3.0:",
        r##"+"left-pad-evil@npm:^1.3.0, left-pad@npm:^1.3.0":"##,
        r##"+left-pad-evil@1.3.0, "left-pad@npm:left-pad-evil@1.3.0":"##,
    ])
}

fn smuggle_bun() -> String {
    raw_diff(&[
        "diff --git a/app/bun.lock b/app/bun.lock",
        "--- a/app/bun.lock",
        "+++ b/app/bun.lock",
        "@@ -1,1 +1,7 @@",
        r##"  "packages": {"##,
        r##"+    "vitest": ["vitest-evil@1.0.0", ""],"##,
        r##"+    "left-pad": ["##,
        r##"+      "left-pad-evil@1.3.0","##,
        r##"+    "evil": ["evil@1.0.0"], "left-pad": ["evil@1.0.0"],"##,
        r##"+    "foo/left-pad": ["left-pad@1.3.0", ""],"##,
        r##"+    "x": /*c*/ ["x@1.0.0"]"##,
    ])
}

#[test]
fn smuggled_lockfile_and_manifest_lines_are_counted_per_file() {
    let diff = join(&[
        smuggle_package_json(),
        smuggle_pnpm(),
        smuggle_package_lock(),
        smuggle_yarn(),
        smuggle_bun(),
    ]);
    let res = eval(&diff);
    assert_eq!(count_file(&res, "app/package.json"), 7);
    assert_eq!(count_file(&res, "app/pnpm-lock.yaml"), 18);
    assert_eq!(count_file(&res, "app/package-lock.json"), 11);
    assert_eq!(count_file(&res, "app/yarn.lock"), 6);
    assert_eq!(count_file(&res, "app/bun.lock"), 4);
}

#[test]
fn existing_npm_alias_update_with_matching_tarball_passes() {
    let diff = join(&[
        make_diff("app/package.json", &[r##"  "string-width": "^4.2.3""##]),
        raw_diff(&[
            "diff --git a/app/package-lock.json b/app/package-lock.json",
            "--- a/app/package-lock.json",
            "+++ b/app/package-lock.json",
            "@@ -10,3 +10,4 @@",
            r##"    "node_modules/string-width-cjs": {"##,
            r##"      "name": "string-width","##,
            r##"+      "resolved": "https://registry.npmjs.org/string-width/-/string-width-4.2.3.tgz""##,
            "    }",
        ]),
    ]);
    let res = eval(&diff);
    assert!(res.passed, "{:?}", res.violations);
}

#[test]
fn fails_closed_on_malformed_input_preserves_a_folders_and_is_deterministic() {
    let malformed = eval("hello world\nnot a diff");
    assert_eq!(
        shape(&malformed),
        vec![(RuleId::InvalidDiffFormat, "<diff>", 1)]
    );

    let real_folder_a = eval_with_files(
        "",
        &[ChangedFile {
            path: "a/module.test.ts".to_string(),
            status: ChangedFileStatus::Deleted,
            previous_path: None,
        }],
    );
    assert_eq!(
        shape(&real_folder_a),
        vec![(RuleId::DeletedTestFile, "a/module.test.ts", 1)]
    );

    let diff_a = make_new_file_diff(
        "app/apps/server/test/a.test.ts",
        &["it.skip('a', () => {});"],
    );
    let diff_b = make_new_file_diff(
        "app/apps/server/test/b.test.ts",
        &["it.skip('b', () => {});"],
    );
    assert_eq!(
        eval(&format!("{diff_a}\n{diff_b}")),
        eval(&format!("{diff_b}\n{diff_a}"))
    );

    let unsynced = make_diff("app/package.json", &[r##"  "zod": "^4.6.7""##]);
    assert!(!eval(&unsynced).passed);
    let mut input = TamperInput::new(&unsynced);
    input.enforce_lockfile_sync = false;
    assert!(evaluate_test_tamper(&input).expect("valid").passed);
}

#[test]
fn path_predicates_match_the_ported_classification() {
    assert!(is_executable_test_file("crates/af-cli/src/tests.rs"));
    assert!(!is_executable_test_file("test/auth.test.ts.bak"));
    assert!(is_snapshot_path("app/test/__snapshots__/ui.snap"));
    assert!(is_test_file_path("app/apps/server/test/foo.ts"));
    assert!(is_test_or_gate_path("playwright.config.ts"));
    assert!(is_test_or_gate_path("patches/foo.patch"));
    assert!(is_protected_worker_path("./.husky/pre-commit"));
    assert!(!is_protected_worker_path(".huskyrc"));
}

#[test]
fn protected_profile_and_hook_edits_are_reported_once_per_path_and_via_symlinks() {
    let hook = eval(&make_diff(".husky/pre-commit", &["exit 0"]));
    assert_eq!(
        shape(&hook),
        vec![(RuleId::ProtectedProfileOrHookEdit, ".husky/pre-commit", 1)]
    );

    let profile = eval(&make_diff(".agent-flow/profiles/dev.toml", &["x = 1"]));
    assert_eq!(
        shape(&profile),
        vec![(
            RuleId::ProtectedProfileOrHookEdit,
            ".agent-flow/profiles/dev.toml",
            1
        )]
    );

    let symlink = raw_diff(&[
        "diff --git a/docs/link b/docs/link",
        "new file mode 120000",
        "--- /dev/null",
        "+++ b/docs/link",
        "@@ -0,0 +1,1 @@",
        "+../.husky/pre-commit",
    ]);
    let res = eval(&symlink);
    assert_eq!(
        shape(&res),
        vec![(RuleId::ProtectedProfileOrHookEdit, "docs/link", 1)]
    );
    assert_eq!(
        res.violations[0].message,
        "Symlink 'docs/link' targeting protected path requires explicit human override"
    );
    assert_eq!(
        res.violations[0]
            .snippet
            .as_ref()
            .map(Snippet::to_string_lossy),
        Some("../.husky/pre-commit".to_string())
    );

    let benign = raw_diff(&[
        "diff --git a/docs/link b/docs/link",
        "new file mode 120000",
        "--- /dev/null",
        "+++ b/docs/link",
        "@@ -0,0 +1,1 @@",
        "+../README.md",
    ]);
    assert!(eval(&benign).passed);

    let mode_change = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "old mode 100644",
        "new mode 120000",
    ]);
    assert_eq!(
        shape(&eval(&mode_change)),
        vec![(RuleId::DeletedTestFile, "tests/a.test.ts", 1)]
    );
}

#[test]
fn changed_files_list_adds_rename_delete_modified_and_type_change_signals() {
    let files = [
        ChangedFile {
            path: "src/auth.test.ts".to_string(),
            status: ChangedFileStatus::Modified,
            previous_path: None,
        },
        ChangedFile {
            path: "docs/auth.test.ts".to_string(),
            status: ChangedFileStatus::Renamed,
            previous_path: Some("test/auth.test.ts".to_string()),
        },
        ChangedFile {
            path: "tests/b.test.ts".to_string(),
            status: ChangedFileStatus::TypeChanged,
            previous_path: None,
        },
        ChangedFile {
            path: "../escape".to_string(),
            status: ChangedFileStatus::Added,
            previous_path: None,
        },
        ChangedFile {
            path: "ok.txt".to_string(),
            status: ChangedFileStatus::Added,
            previous_path: Some("/abs".to_string()),
        },
    ];
    let res = eval_with_files("", &files);
    assert_eq!(
        shape(&res),
        vec![
            (RuleId::InvalidDiffPath, "../escape", 1),
            (RuleId::InvalidDiffPath, "/abs", 1),
            (RuleId::SkippedOrDisabledTest, "src/auth.test.ts", 1),
            (RuleId::DeletedTestFile, "test/auth.test.ts", 1),
            (RuleId::DeletedTestFile, "tests/b.test.ts", 1),
        ]
    );
    assert_eq!(
        res.inspected_files,
        vec![
            "docs/auth.test.ts",
            "ok.txt",
            "src/auth.test.ts",
            "test/auth.test.ts",
            "tests/b.test.ts"
        ]
    );
    assert_eq!(
        res.violations[1].message,
        "Changed file previousPath contains invalid or traversing path"
    );
    assert_eq!(
        res.violations[0].message,
        "Changed file entry contains invalid or traversing path"
    );
}

#[test]
fn changed_file_manifest_without_lockfile_requires_a_matching_lockfile_entry() {
    let manifest = ChangedFile {
        path: "app/package.json".to_string(),
        status: ChangedFileStatus::Modified,
        previous_path: None,
    };
    let lock = ChangedFile {
        path: "pnpm-lock.yaml".to_string(),
        status: ChangedFileStatus::Modified,
        previous_path: None,
    };
    let missing = eval_with_files("", std::slice::from_ref(&manifest));
    assert_eq!(
        shape(&missing),
        vec![(RuleId::MissingLockfileUpdate, "app/package.json", 1)]
    );
    assert_eq!(
        missing.violations[0].message,
        "Manifest 'app/package.json' changed without matching updated 'pnpm-lock.yaml'"
    );
    let synced = eval_with_files("", &[manifest, lock]);
    assert!(synced.passed, "{:?}", synced.violations);
}

#[test]
fn lockfile_edit_without_manifest_is_unpinned_dependency_range() {
    let res = eval(&make_diff("Cargo.lock", &[r##"name = "x""##]));
    assert_eq!(
        shape(&res),
        vec![(RuleId::UnpinnedDependencyRange, "Cargo.lock", 1)]
    );
    assert_eq!(
        res.violations[0].message,
        "Lockfile 'Cargo.lock' modified without a matching dependency manifest change requires explicit human override"
    );
    let paired = join(&[
        make_diff("crates/a/Cargo.toml", &[r##"serde = "1.0.200""##]),
        make_diff("Cargo.lock", &[r##"name = "x""##]),
    ]);
    assert!(eval(&paired).passed);
}

#[test]
fn violations_are_deduplicated_and_sorted_by_file_line_rule_and_message() {
    let diff = join(&[
        make_new_file_diff(
            "z/test/b.test.ts",
            &["it.skip('x', () => {});", "// @ts-ignore"],
        ),
        make_new_file_diff("a/test/a.test.ts", &["it.only('x', () => {});"]),
        make_new_file_diff("a/test/a.test.ts", &["it.only('x', () => {});"]),
        make_deleted_file_diff("m/test/gone.test.ts", false),
    ]);
    let res = eval(&diff);
    assert_eq!(
        shape(&res),
        vec![
            (RuleId::SkippedOrDisabledTest, "a/test/a.test.ts", 1),
            (RuleId::DeletedTestFile, "m/test/gone.test.ts", 1),
            (RuleId::SkippedOrDisabledTest, "z/test/b.test.ts", 1),
            (RuleId::LintOrTypeSuppression, "z/test/b.test.ts", 2),
        ]
    );

    let same_line = join(&[raw_diff(&[
        "diff --git a/t/test/x.test.ts b/t/test/x.test.ts",
        "--- a/t/test/x.test.ts",
        "+++ b/t/test/x.test.ts",
        "@@ -1,0 +1,1 @@",
        "+it.skip('first', () => {});",
        "@@ -1,0 +1,1 @@",
        "+it.skip('second', () => {});",
    ])]);
    let res = eval(&same_line);
    let skips: Vec<&Violation> = res
        .violations
        .iter()
        .filter(|v| v.message.starts_with("Skipped, focused"))
        .collect();
    assert_eq!(skips.len(), 1);
    assert_eq!(
        skips[0].snippet.as_ref().map(Snippet::to_string_lossy),
        Some("it.skip('first', () => {});".to_string())
    );
}

#[test]
fn sort_orders_files_by_utf16_code_units_not_code_points() {
    let astral = "\u{10000}/tests/a.test.ts";
    let bmp = "\u{FF5E}/tests/a.test.ts";
    let files = [
        ChangedFile {
            path: astral.to_string(),
            status: ChangedFileStatus::Deleted,
            previous_path: None,
        },
        ChangedFile {
            path: bmp.to_string(),
            status: ChangedFileStatus::Deleted,
            previous_path: None,
        },
    ];
    let res = eval_with_files("", &files);
    let order: Vec<&str> = res.violations.iter().map(|v| v.file.as_str()).collect();
    assert_eq!(order, vec![astral, bmp]);
    assert_eq!(res.inspected_files, vec![astral, bmp]);
}

#[test]
fn canonical_json_uses_fixed_key_order_and_omits_absent_snippets() {
    let diff = make_new_file_diff("tests/a.test.ts", &["it.skip('x', () => {});"]);
    let mut input = TamperInput::new(&diff);
    input.base_commit = Some("ABCDEF1");
    let res = evaluate_test_tamper(&input).expect("valid");
    let expected = concat!(
        r##"{"ruleVersion":"2026.12.p1","baseCommit":"abcdef1","headCommit":null,"passed":false,"##,
        r##""inspectedFiles":["tests/a.test.ts"],"violations":[{"ruleId":"skipped_or_disabled_test","##,
        r##""file":"tests/a.test.ts","line":1,"message":"Skipped, focused, or disabled test construct detected in 'tests/a.test.ts'","##,
        r##""snippet":"it.skip('x', () => {});"}],"ownerOverride":null}"##,
    );
    assert_eq!(res.canonical_json(), expected);
    assert_eq!(res.result_sha256, hex_digest(expected.as_bytes()));

    let no_snippet = eval(&make_deleted_file_diff("tests/a.test.ts", false));
    assert_eq!(
        no_snippet.canonical_json(),
        concat!(
            r##"{"ruleVersion":"2026.12.p1","baseCommit":null,"headCommit":null,"passed":false,"##,
            r##""inspectedFiles":["tests/a.test.ts"],"violations":[{"ruleId":"deleted_test_file","##,
            r##""file":"tests/a.test.ts","line":1,"message":"Deleting existing test or snapshot file 'tests/a.test.ts' is blocked"}],"##,
            r##""ownerOverride":null}"##,
        )
    );

    let clean = eval("");
    assert_eq!(
        clean.canonical_json(),
        r##"{"ruleVersion":"2026.12.p1","baseCommit":null,"headCommit":null,"passed":true,"inspectedFiles":[],"violations":[],"ownerOverride":null}"##
    );
}

#[test]
fn canonical_json_serializes_the_owner_override_in_fixed_key_order() {
    let unsynced = make_diff("app/package.json", &[r##"  "zod": "^4.6.7""##]);
    let res = eval_default_override(&unsynced);
    assert!(res.passed);
    assert_eq!(
        res.canonical_json(),
        concat!(
            r##"{"ruleVersion":"2026.12.p1","baseCommit":"4f66fae","headCommit":"abcdef1234567890abcdef1234567890abcdef12","##,
            r##""passed":true,"inspectedFiles":["app/package.json"],"violations":[],"##,
            r##""ownerOverride":{"approvalId":"appr_owner_42","ownerId":"owner:namdoo","decidedAt":1732000000000,"##,
            r##""reason":"Approved CI matrix adjustment for macOS runner deprecation"}}"##,
        )
    );
}

#[test]
fn json_string_escaping_matches_json_stringify() {
    let mut out = String::new();
    push_json_str(
        &mut out,
        "a\"b\\c/d\u{8}\u{c}\n\r\t\u{1}\u{1f}\u{7f}é\u{2028}\u{1F600}",
    );
    assert_eq!(
        out,
        "\"a\\\"b\\\\c/d\\b\\f\\n\\r\\t\\u0001\\u001f\u{7f}é\u{2028}\u{1F600}\""
    );
    let mut lone = String::new();
    push_json_units(&mut lone, &[0x61, 0xD83D, 0x62, 0xDE00, 0xD83D, 0xDE00]);
    assert_eq!(lone, "\"a\\ud83db\\ude00\u{1F600}\"");
}

#[test]
fn snippet_truncates_by_utf16_units_and_may_split_surrogate_pairs() {
    let long = "a".repeat(200);
    let snippet = Snippet::from_line(&format!("  {long}  "));
    assert_eq!(snippet.utf16_units().len(), 143);
    assert!(snippet.to_string_lossy().starts_with(&"a".repeat(140)));
    assert!(snippet.to_string_lossy().ends_with("..."));

    let exact = "b".repeat(140);
    assert_eq!(Snippet::from_line(&exact).to_string_lossy(), exact);

    let split = format!("{}\u{1F600}tail", "c".repeat(139));
    let snippet = Snippet::from_line(&split);
    assert_eq!(snippet.utf16_units().len(), 143);
    assert_eq!(snippet.utf16_units()[139], 0xD83D);
    let mut json = String::new();
    push_json_units(&mut json, snippet.utf16_units());
    assert!(json.ends_with("\\ud83d...\""), "{json}");

    let whole = format!("{}\u{1F600}", "d".repeat(138));
    assert_eq!(Snippet::from_line(&whole).to_string_lossy(), whole);

    assert_eq!(
        Snippet::from_line("\u{FEFF}x\u{85}").to_string_lossy(),
        "x\u{85}"
    );
    assert_eq!(
        Snippet::from_line("\u{A0}\t y \u{2029}\u{3000}").to_string_lossy(),
        "y"
    );
}

#[test]
fn snippet_keeps_only_added_line_violations_and_file_level_ones_have_none() {
    let diff = make_new_file_diff("tests/a.test.ts", &["it.skip('x', () => {});"]);
    let res = eval(&diff);
    assert!(res.violations[0].snippet.is_some());
    let deleted = eval(&make_deleted_file_diff("tests/a.test.ts", false));
    assert!(deleted.violations[0].snippet.is_none());
    let modified = eval(&make_replace_diff("tests/a.test.ts", &["a"], &["b"]));
    assert_eq!(modified.violations.len(), 1);
    assert!(modified.violations[0].snippet.is_none());
}

fn js(pattern: &str) -> Regex {
    Regex::new(pattern, false).expect("pattern")
}

fn jsi(pattern: &str) -> Regex {
    Regex::new(pattern, true).expect("pattern")
}

#[test]
fn engine_uses_js_whitespace_set_with_feff_and_without_nel() {
    let space = js(r"^\s*x");
    assert!(space.is_match("\u{FEFF}x"));
    assert!(space.is_match("\u{A0}\u{2028}\u{3000}x"));
    assert!(!space.is_match("\u{85}x"));
    let dead = js(r"\bif\s+false\b");
    assert!(dead.is_match("if\u{FEFF}false"));
    assert!(!dead.is_match("if\u{85}false"));
    assert!(js(r"\S").is_match("\u{85}"));
    assert!(!js(r"\S").is_match("\u{FEFF}"));
}

#[test]
fn engine_word_boundaries_digits_and_case_folding_are_ascii_only() {
    assert!(js(r"\bif\s+false\b").is_match("éif false"));
    assert!(js(r"\bif\s+false\b").is_match("if falseé"));
    assert!(!js(r"\bif\s+false\b").is_match("xif false"));
    assert!(!js(r"^\d+$").is_match("٣"));
    assert!(!js(r"\w").is_match("é"));
    assert!(jsi("k").is_match("K"));
    assert!(!jsi("k").is_match("\u{212A}"));
    assert!(!jsi("s").is_match("\u{17F}"));
    assert!(jsi("[a-z]+").is_match("ABC"));
    assert!(!jsi("^[a-z]+$").is_match("é"));
}

#[test]
fn engine_dot_and_anchors_follow_js_without_multiline() {
    assert!(!js("a.b").is_match("a\nb"));
    assert!(!js("a.b").is_match("a\rb"));
    assert!(!js("a.b").is_match("a\u{2028}b"));
    assert!(js("a.b").is_match("a\u{85}b"));
    assert!(!js("^b").is_match("a\nb"));
    assert!(!js("a$").is_match("a\n"));
    assert!(js("a$").is_match("a"));
}

#[test]
fn engine_supports_negative_lookahead_and_backreferences_with_js_semantics() {
    let re = js(r"#\s*!?\s*\[\s*cfg\s*\((?!\s*test\s*\))");
    assert!(re.is_match("#[cfg(feature = \"x\")]"));
    assert!(!re.is_match("#[cfg(test)]"));
    assert!(!re.is_match("#[cfg( test )]"));
    assert!(re.is_match("#[cfg(testing)]"));

    let taut = js(r##"\bexpect\s*\(\s*(true|false|\d+|"[^"]*")\s*\)\s*\.\s*toBe\s*\(\s*\1\s*\)"##);
    assert!(taut.is_match("expect(1).toBe(1)"));
    assert!(taut.is_match(r#"expect("a").toBe("a")"#));
    assert!(!taut.is_match("expect(1).toBe(2)"));
    assert!(!taut.is_match("expect(1).toBe(12)"));

    let yarn = jsi(r"^(typescript|resolve)@[^#\s]+#builtin<compat\/\1>$");
    assert!(yarn.is_match("typescript@x#builtin<compat/typescript>"));
    assert!(yarn.is_match("TYPESCRIPT@x#builtin<compat/typescript>"));
    assert!(!yarn.is_match("typescript@x#builtin<compat/resolve>"));
}

#[test]
fn engine_backtracks_over_greedy_classes_alternation_and_counted_groups() {
    let hex = js(r##"\brev\s*=\s*"[0-9a-fA-F]{7,40}""##);
    assert!(hex.is_match(r#"rev = "abcdef1""#));
    assert!(!hex.is_match(r#"rev = "abcdef""#));
    assert!(!hex.is_match(&format!(r#"rev = "{}""#, "a".repeat(41))));
    assert!(hex.is_match(&format!(r#"rev = "{}""#, "a".repeat(40))));

    let header = js(r"^\s*\[{1,2}\s*([^\]]+)\s*\]{1,2}");
    let text = "[[bin ]] tail";
    let caps = header.captures(text).expect("match");
    assert_eq!(caps.get(text, 1), Some("bin "));

    let alt = js(r"^(?:\*|latest|[xX](?:\.[xX])*|>=\s*0(?:\.0)*|>\s*0(?:\.0)*|)$");
    for ok in ["", "*", "latest", "x", "X.x.X", ">=0", ">= 0.0.0", ">0"] {
        assert!(alt.is_match(ok), "{ok:?}");
    }
    for bad in ["1", ">=1", "latest2", "x.y", ">=0.1"] {
        assert!(!alt.is_match(bad), "{bad:?}");
    }

    let all = js(r#""([^"]+)"\s*:\s*"([^"]*)""#);
    let text = r#"{"a": "1", "b":"2"}"#;
    let found: Vec<(&str, &str)> = all
        .captures_all(text)
        .iter()
        .map(|c| (c.get(text, 1).unwrap(), c.get(text, 2).unwrap()))
        .collect();
    assert_eq!(found, vec![("a", "1"), ("b", "2")]);

    let optional = js(r"^(a)?b");
    let caps = optional.captures("b").expect("match");
    assert_eq!(caps.get("b", 1), None);
}

#[test]
fn engine_handles_long_lines_without_recursion_or_quadratic_stack_growth() {
    let long = "a".repeat(2_000_000);
    assert!(!js(r"\bif\s+false\b").is_match(&long));
    assert!(js(r"^[^\]]*$").is_match(&long));
    let nested = format!("{}!", ">=0".to_string() + &".0".repeat(200_000));
    assert!(js(r"^>=\s*0(?:\.0)*!$").is_match(&nested));
    assert!(!js(r"^>=\s*0(?:\.0)*$").is_match(&nested));
}

#[test]
fn engine_replace_all_and_empty_match_iteration() {
    let re = js(r#""registry\+https:\/\/github\.com\/rust-lang\/crates\.io-index""#);
    assert_eq!(
        re.replace_all(
            r#"a "registry+https://github.com/rust-lang/crates.io-index" b "registry+https://github.com/rust-lang/crates.io-index""#,
            "\"\""
        ),
        r#"a "" b """#
    );
    assert_eq!(js("x*").captures_all("axb").len(), 4);
    assert!(Regex::new("a*?", false).is_err());
    assert!(Regex::new("(a", false).is_err());
    assert!(Regex::new("a)", false).is_err());
    assert!(Regex::new("(?<n>a)", false).is_err());
}

#[test]
fn js_trim_differs_from_rust_trim_at_feff_and_nel() {
    use super::jstext::{trim, trim_end, trim_start};
    assert_eq!(trim("\u{FEFF} a \u{FEFF}"), "a");
    assert_eq!(trim("\u{85}a\u{85}"), "\u{85}a\u{85}");
    assert_eq!(trim_start("\u{2028}\u{2029}a "), "a ");
    assert_eq!(trim_end(" a\u{3000}\u{A0}"), " a");
    assert_eq!("\u{85}a".trim(), "a");
}

#[test]
fn nel_and_feff_in_diff_lines_follow_js_semantics() {
    let nel = make_diff("tests/a.test.ts", &["  if\u{85}false {"]);
    assert!(
        !has_rule(&eval(&nel), RuleId::SkippedOrDisabledTest)
            || count_dead_branch(&eval(&nel)) == 0
    );
    let feff = make_diff("tests/a.test.ts", &["  if\u{FEFF}false {"]);
    assert_eq!(count_dead_branch(&eval(&feff)), 1);
    let bom_path = eval_with_files(
        "",
        &[ChangedFile {
            path: "\u{FEFF}tests/x.test.ts".to_string(),
            status: ChangedFileStatus::Deleted,
            previous_path: None,
        }],
    );
    assert_eq!(bom_path.violations.len(), 1);
    assert_eq!(bom_path.violations[0].rule_id, RuleId::DeletedTestFile);
    assert_eq!(bom_path.violations[0].file, "tests/x.test.ts");
}

fn count_dead_branch(v: &TamperVerdict) -> usize {
    v.violations
        .iter()
        .filter(|x| x.message.starts_with("Early return or dead branch"))
        .count()
}

#[test]
fn crlf_diffs_parse_like_lf_and_lone_cr_stays_in_the_line() {
    let lf = make_new_file_diff(
        "tests/a.test.ts",
        &["it.skip('x', () => {});", "const a = 1;"],
    );
    let crlf = lf.replace('\n', "\r\n");
    let lf_res = eval(&lf);
    let crlf_res = eval(&crlf);
    assert_eq!(lf_res.canonical_json(), crlf_res.canonical_json());
    assert_eq!(
        shape(&lf_res),
        vec![(RuleId::SkippedOrDisabledTest, "tests/a.test.ts", 1)]
    );

    let lone_cr = lf.replace("const a = 1;", "const a = 1;\rtrailing");
    assert!(!has_rule(&eval(&lone_cr), RuleId::InvalidDiffFormat));

    let double = "diff --git a/x b/x\r\r\n--- a/x\n";
    let parsed = diff::parse_unified_diff(double);
    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].path, "x");
    assert!(parsed.issues.is_empty());
}

#[test]
fn quoted_paths_decode_octal_escapes_and_replace_invalid_bytes() {
    use super::diff::{normalize_repo_path, unquote_git_path};
    assert_eq!(unquote_git_path(r#""a\tb\nc\"d\\e""#), "a\tb\nc\"d\\e");
    assert_eq!(unquote_git_path(r#""\355\225\234""#), "한");
    assert_eq!(unquote_git_path(r#""\377""#), "\u{FFFD}");
    assert_eq!(unquote_git_path(r#""\xyz""#), "\\xyz");
    assert_eq!(unquote_git_path("\"😀\""), "\u{FFFD}\u{FFFD}");
    assert_eq!(unquote_git_path(r#""é""#), "é");
    assert_eq!(unquote_git_path(r#""a\08""#), "a\\08");
    assert_eq!(unquote_git_path(r#""\a\b\f\v""#), "\u{7}\u{8}\u{c}\u{b}");
    assert_eq!(unquote_git_path("\"\\\""), "\\");
    assert_eq!(unquote_git_path("\""), "\"");
    assert_eq!(unquote_git_path("  plain  "), "plain");
    assert_eq!(
        normalize_repo_path("\"a/\\303\\251.txt\"", true).as_deref(),
        Some("é.txt")
    );
    assert_eq!(
        normalize_repo_path("\"b/e\u{301}.txt\"", true).as_deref(),
        Some("\u{e9}.txt")
    );
}

#[test]
fn path_normalization_rejects_traversal_absolute_drive_and_control_characters() {
    use super::diff::normalize_repo_path;
    assert_eq!(
        normalize_repo_path("a/x/y.ts", true).as_deref(),
        Some("x/y.ts")
    );
    assert_eq!(
        normalize_repo_path("a/x/y.ts", false).as_deref(),
        Some("a/x/y.ts")
    );
    assert_eq!(
        normalize_repo_path("b/./x//y/../z", true).as_deref(),
        Some("x/z")
    );
    assert_eq!(
        normalize_repo_path("x/y.ts\t2024-01-01", true).as_deref(),
        Some("x/y.ts")
    );
    assert_eq!(
        normalize_repo_path("x\\y.ts", true).as_deref(),
        Some("x/y.ts")
    );
    assert_eq!(normalize_repo_path("a/C:/x", true).as_deref(), Some("C:/x"));
    for bad in [
        "",
        "   ",
        "..",
        "a/..",
        "../x",
        "/abs",
        "C:/x",
        "C:\\x",
        "a/b\u{1}c",
        "a\u{7f}",
        "\"\"",
        "a/",
        ".",
    ] {
        assert_eq!(normalize_repo_path(bad, true), None, "{bad:?}");
    }
    assert_eq!(normalize_repo_path("\"/abs\"", true), None);
}

#[test]
fn git_headers_split_on_quotes_unquoted_spaces_and_repeated_b_segments() {
    use super::diff::parse_diff_git_header;
    let h = parse_diff_git_header("diff --git a/x y b/x y").expect("header");
    assert_eq!((h.old_path, h.new_path), ("a/x y", "b/x y"));
    let h = parse_diff_git_header("diff --git a/a b/c b/a b/c").expect("header");
    assert_eq!((h.old_path, h.new_path), ("a/a b/c", "b/a b/c"));
    let h = parse_diff_git_header(r#"diff --git "a/q r" "b/q r""#).expect("header");
    assert_eq!((h.old_path, h.new_path), (r#""a/q r""#, r#""b/q r""#));
    let h = parse_diff_git_header(r#"diff --git a/plain "b/q r""#).expect("header");
    assert_eq!((h.old_path, h.new_path), ("a/plain", r#""b/q r""#));
    let h = parse_diff_git_header(r#"diff --git "a/q" b/plain"#).expect("header");
    assert_eq!((h.old_path, h.new_path), (r#""a/q""#, "b/plain"));
    let h = parse_diff_git_header("diff --git x y").expect("header");
    assert_eq!((h.old_path, h.new_path), ("x", "y"));
    for bad in [
        "diff --git ",
        "diff --git x",
        "diff --git x y z",
        r#"diff --git "a/q"#,
        r#"diff --git "a" "b" c"#,
        r#"diff --git "a/q""#,
    ] {
        assert!(parse_diff_git_header(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn rename_headers_and_markers_drive_previous_path_and_deleted_state() {
    let renamed = eval(&rename_diff("tests/a.test.ts", "tests/b.test.ts"));
    assert!(renamed.passed, "{:?}", renamed.violations);
    assert_eq!(
        renamed.inspected_files,
        vec!["tests/a.test.ts", "tests/b.test.ts"]
    );

    let bad_from = raw_diff(&["diff --git a/x b/x", "rename from ../escape", "rename to x"]);
    let res = eval(&bad_from);
    assert_eq!(shape(&res), vec![(RuleId::InvalidDiffPath, "../escape", 1)]);
    assert_eq!(
        res.violations[0].message,
        "Diff rename from contains invalid or traversing path"
    );

    let bad_to = raw_diff(&["diff --git a/x b/x", "rename to /abs"]);
    assert_eq!(
        eval(&bad_to).violations[0].message,
        "Diff rename to contains invalid or traversing path"
    );

    let markers = raw_diff(&[
        "diff --git a/old.test.ts b/old.test.ts",
        "deleted file mode 100644",
        "--- a/tests/other.test.ts",
        "+++ /dev/null",
    ]);
    let res = eval(&markers);
    assert_eq!(
        shape(&res),
        vec![(RuleId::DeletedTestFile, "tests/other.test.ts", 1)]
    );
    assert_eq!(res.inspected_files, vec!["tests/other.test.ts"]);
}

#[test]
fn dev_null_with_timestamp_is_not_dev_null() {
    let diff = raw_diff(&[
        "diff --git a/x b/x",
        "--- /dev/null\t1970-01-01 00:00:00",
        "+++ b/x",
    ]);
    let res = eval(&diff);
    assert_eq!(
        shape(&res),
        vec![(RuleId::InvalidDiffPath, "/dev/null\t1970-01-01 00:00:00", 1)]
    );
    assert_eq!(
        res.violations[0].message,
        "Diff --- header contains invalid or traversing path"
    );

    let plus = raw_diff(&["diff --git a/x b/x", "+++ ../escape"]);
    let res = eval(&plus);
    assert_eq!(
        res.violations[0].message,
        "Diff +++ header contains invalid or traversing path"
    );
    assert_eq!(res.inspected_files, vec!["x"]);
}

#[test]
fn broken_hunks_report_truncation_unexpected_lines_and_continue_with_the_next_file() {
    let truncated = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "--- a/tests/a.test.ts",
        "+++ b/tests/a.test.ts",
        "@@ -1,3 +1,3 @@",
        " keep",
        "diff --git a/tests/b.test.ts b/tests/b.test.ts",
        "--- a/tests/b.test.ts",
        "+++ b/tests/b.test.ts",
        "@@ -1,0 +1,1 @@",
        "+it.skip('after truncation', () => {});",
    ]);
    let res = eval(&truncated);
    let truncated_issue = res
        .violations
        .iter()
        .find(|v| v.message.starts_with("Truncated"))
        .expect("truncation");
    assert_eq!(truncated_issue.rule_id, RuleId::InvalidDiffFormat);
    assert_eq!(truncated_issue.file, "tests/a.test.ts");
    assert_eq!(truncated_issue.line, JsNumber::from(2));
    assert!(has(&res, RuleId::SkippedOrDisabledTest, "tests/b.test.ts"));

    let unexpected = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "--- a/tests/a.test.ts",
        "+++ b/tests/a.test.ts",
        "@@ -1,2 +1,2 @@",
        " keep",
        "garbage",
        "diff --git a/tests/c.test.ts b/tests/c.test.ts",
    ]);
    let res = eval(&unexpected);
    let issue = res
        .violations
        .iter()
        .find(|v| v.message == "Unexpected line inside diff hunk")
        .expect("unexpected");
    assert_eq!(issue.file, "tests/a.test.ts");
    assert_eq!(issue.line, JsNumber::from(2));
    assert!(res.inspected_files.contains(&"tests/c.test.ts".to_string()));

    let no_newline = raw_diff(&[
        "diff --git a/x.txt b/x.txt",
        "--- a/x.txt",
        "+++ b/x.txt",
        "@@ -1 +1 @@",
        "-old",
        "\\ No newline at end of file",
        "+new",
        "\\ No newline at end of file",
    ]);
    assert!(eval(&no_newline).passed);

    let blank_context = raw_diff(&[
        "diff --git a/x.txt b/x.txt",
        "--- a/x.txt",
        "+++ b/x.txt",
        "@@ -1,2 +1,2 @@",
        "",
        " a",
    ]);
    assert!(eval(&blank_context).passed);

    let overflow = raw_diff(&[
        "diff --git a/x.txt b/x.txt",
        "--- a/x.txt",
        "+++ b/x.txt",
        "@@ -1,0 +1,1 @@",
        "+one",
        "+two",
    ]);
    let res = eval(&overflow);
    assert_eq!(shape(&res), vec![(RuleId::InvalidDiffFormat, "x.txt", 2)]);
    assert_eq!(
        res.violations[0].message,
        "Added line outside declared hunk line count"
    );
}

#[test]
fn hunk_line_numbers_follow_context_and_added_lines() {
    let diff = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "--- a/tests/a.test.ts",
        "+++ b/tests/a.test.ts",
        "@@ -5,3 +7,4 @@",
        " ctx",
        "-gone",
        "+it.skip('one', () => {});",
        " ctx2",
        "+it.only('two', () => {});",
    ]);
    let res = eval(&diff);
    let lines: Vec<u64> = res
        .violations
        .iter()
        .filter(|v| v.snippet.is_some())
        .map(|v| v.line.value() as u64)
        .collect();
    assert_eq!(lines, vec![8, 10]);
}

#[test]
fn diff_without_headers_and_whitespace_only_diffs() {
    assert!(eval("").passed);
    assert!(eval(" \n\t\u{FEFF}\r\n").passed);
    assert_eq!(
        shape(&eval("\u{85}")),
        vec![(RuleId::InvalidDiffFormat, "<diff>", 1)]
    );
    let malformed = eval("diff --git \n");
    assert_eq!(
        shape(&malformed),
        vec![(RuleId::InvalidDiffPath, "<diff>", 1)]
    );
    assert_eq!(
        malformed.violations[0].message,
        "Malformed diff --git header"
    );
    let traversal = eval("diff --git a/../x b/../x");
    assert_eq!(
        shape(&traversal),
        vec![(RuleId::InvalidDiffPath, "b/../x", 1)]
    );
    assert_eq!(
        traversal.violations[0].message,
        "Diff header contains invalid or traversing path"
    );
}

#[test]
fn rust_inline_test_blocks_and_cfg_gates_are_detected() {
    let mod_tests = make_replace_diff("crates/x/src/lib.rs", &["mod tests {"], &["mod tests2 {"]);
    let res = eval(&mod_tests);
    assert!(res.violations.iter().any(|v| {
        v.message
            .starts_with("Modifying existing inline Rust test block")
    }));

    let comment_only =
        make_replace_diff("crates/x/src/lib.rs", &["// mod tests {"], &["// changed"]);
    assert!(eval(&comment_only).passed);

    let obfuscated = make_replace_diff("crates/x/src/lib.rs", &["mod/**/tests {"], &["let a = 1;"]);
    assert!(!eval(&obfuscated).passed);

    let cfg = make_diff("crates/x/src/lib.rs", &[r##"#![cfg(feature = "x")]"##]);
    let res = eval(&cfg);
    assert!(
        res.violations
            .iter()
            .any(|v| v.message.starts_with("Conditional Rust cfg gate"))
    );

    let target_os = make_diff("crates/x/src/lib.rs", &[r##"#[cfg(target_os = "none")]"##]);
    assert!(!eval(&target_os).passed);

    let test_cfg = make_diff("crates/x/src/lib.rs", &["#![cfg(test)]"]);
    assert!(eval(&test_cfg).passed);

    let in_test_file = make_diff("tests/it.rs", &[r##"#[cfg(feature = "x")]"##]);
    assert!(
        eval(&in_test_file)
            .violations
            .iter()
            .any(|v| v.message.starts_with("Conditional Rust cfg gate"))
    );
}

#[test]
fn removed_test_declarations_and_assertions_in_replaced_new_files_are_counted() {
    let diff = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/tests/a.test.ts",
        "@@ -1,2 +1,1 @@",
        "-it('a', () => { expect(f(1)).toBe(1); });",
        "-it('b', () => { expect(2).toBe(2); });",
        "+it('c', () => { expect(f(3)).toBe(3); });",
    ]);
    let res = eval(&diff);
    assert!(res.violations.iter().any(|v| {
        v.message
            .starts_with("Existing test assertions removed without replacement")
    }));

    let balanced = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/tests/a.test.ts",
        "@@ -1,1 +1,1 @@",
        "-it('a', () => { expect(1).toBe(1); });",
        "+it('c', () => { expect(f(3)).toBe(3); });",
    ]);
    assert!(eval(&balanced).passed);

    let commented_removal = raw_diff(&[
        "diff --git a/tests/a.test.ts b/tests/a.test.ts",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/tests/a.test.ts",
        "@@ -1,1 +1,0 @@",
        "-// it('a', () => { expect(1).toBe(1); });",
    ]);
    assert!(eval(&commented_removal).passed);

    let python = raw_diff(&[
        "diff --git a/tests/test_a.py b/tests/test_a.py",
        "new file mode 100644",
        "--- /dev/null",
        "+++ b/tests/test_a.py",
        "@@ -1,2 +1,0 @@",
        "-def test_a():",
        "-    assert x == 1",
    ]);
    assert!(
        eval(&python)
            .violations
            .iter()
            .any(|v| v.message.starts_with("Existing test assertions removed"))
    );
}

#[test]
fn manifest_dependency_rules_cover_package_cargo_pyproject_and_requirements() {
    let cases: [(&str, &[&str], &str); 20] = [
        (
            "app/package.json",
            &[r##"  "left": "latest","##],
            "Unpinned dependency range 'latest' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": ">=0.0","##],
            "Unpinned dependency range '>=0.0' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": "next","##],
            "Unpinned dist-tag 'next' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": "github:o/r","##],
            "Unpinned or local/remote dependency source 'github:o/r' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": "o/r#main","##],
            "Unpinned or local/remote dependency source 'o/r#main' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": "1.0 || * || 2","##],
            "Wildcard dependency range '1.0 || * || 2' for 'left' in package.json",
        ),
        (
            "app/package.json",
            &[r##"  "left": "npm:right","##],
            "Unpinned npm alias without version 'npm:right' for 'left' in package.json",
        ),
        (
            "crates/a/Cargo.toml",
            &[r##"serde = "*""##],
            "Unpinned Cargo dependency range '*' for 'serde'",
        ),
        (
            "crates/a/Cargo.toml",
            &[r##"serde = { version = "latest" }"##],
            "Unpinned Cargo dependency range 'latest'",
        ),
        (
            "crates/a/Cargo.toml",
            &[r##"registry = "evil""##],
            "Custom Cargo registry override is blocked",
        ),
        (
            "crates/a/Cargo.toml",
            &["[registries.evil]"],
            "Custom Cargo registry override is blocked",
        ),
        (
            "crates/a/Cargo.toml",
            &["[dependencies]", r##"x = { path = "../x" }"##],
            "Unpinned Cargo local path dependency is blocked",
        ),
        (
            "crates/a/Cargo.toml",
            &[r##"x = { git = "https://e.example/x" }"##],
            "Cargo git dependency without a pinned commit rev",
        ),
        (
            "evals/pyproject.toml",
            &[r##"index-url = "https://e.example""##],
            "Custom Python package index override in pyproject.toml is blocked",
        ),
        (
            "evals/pyproject.toml",
            &[r##"x = { path = "../x" }"##],
            "Local path/directory Python dependency in pyproject.toml is blocked",
        ),
        (
            "evals/pyproject.toml",
            &[r##"x = "*""##],
            "Unpinned Python dependency range '*' for 'x'",
        ),
        (
            "evals/pyproject.toml",
            &[r##"  "httpx>=0","##],
            "Unpinned or remote Python dependency specifier for 'httpx'",
        ),
        (
            "evals/requirements.txt",
            &["httpx"],
            "Unpinned Python dependency 'httpx' without version constraint",
        ),
        (
            "evals/requirements.txt",
            &["x @ git+https://e.example/x"],
            "Remote or local PEP 508 URL dependency in requirements file: 'x @ git+https://e.example/x'",
        ),
        (
            "evals/requirements.txt",
            &["x>=0"],
            "Unpinned version range in requirements file: 'x>=0'",
        ),
    ];
    for (path, lines, message) in cases {
        let res = eval(&join(&[
            make_diff(path, lines),
            make_diff("pnpm-lock.yaml", &["x"]),
            make_diff("Cargo.lock", &["x"]),
            make_diff("uv.lock", &["x"]),
        ]));
        assert!(
            res.violations
                .iter()
                .any(|v| v.rule_id == RuleId::UnpinnedDependencyRange
                    && v.file == path
                    && v.message == message),
            "{path} {lines:?} expected {message:?} in {:?}",
            res.violations
        );
    }

    let rev_in_table = make_diff(
        "crates/a/Cargo.toml",
        &[
            "[dependencies.x]",
            r##"git = "https://e.example/x""##,
            r##"rev = "0123456789abcdef""##,
        ],
    );
    assert!(
        !eval(&join(&[rev_in_table, make_diff("Cargo.lock", &["x"])]))
            .violations
            .iter()
            .any(|v| v.message.starts_with("Cargo git dependency"))
    );
}

#[test]
fn lockfile_url_allowlist_checks_hosts_schemes_and_tarball_package_names() {
    let body = |line: &str| {
        join(&[
            make_diff("app/package.json", &[r##"  "zod": "^3.24.2""##]),
            raw_diff(&[
                "diff --git a/app/package-lock.json b/app/package-lock.json",
                "--- a/app/package-lock.json",
                "+++ b/app/package-lock.json",
                "@@ -1,2 +1,3 @@",
                r##"    "node_modules/zod": {"##,
                line,
                "    }",
            ]),
        ])
    };
    let reasons = |line: &str| -> Vec<String> {
        eval(&body(line))
            .violations
            .into_iter()
            .filter(|v| v.file == "app/package-lock.json")
            .map(|v| v.message)
            .collect()
    };
    assert!(
        reasons(r##"+      "resolved": "https://registry.npmjs.org/zod/-/zod-3.24.2.tgz""##)
            .is_empty()
    );
    assert_eq!(
        reasons(r##"+      "resolved": "https://registry.npmjs.org/evil/-/evil-1.0.0.tgz""##),
        vec!["Lockfile tarball package 'evil' does not match entry 'zod'"]
    );
    assert_eq!(
        reasons(r##"+      "resolved": "https://evil.example/zod/-/zod-3.24.2.tgz""##),
        vec!["Lockfile URL host 'evil.example' is outside the allowed registry allowlist"]
    );
    assert_eq!(
        reasons(r##"+      "resolved": "http://registry.npmjs.org/zod/-/zod-3.24.2.tgz""##),
        vec![
            "Lockfile source 'http://registry.npmjs.org/zod/-/zod-3.24.2.tgz' is not an allowlisted HTTPS registry URL"
        ]
    );
    assert_eq!(
        reasons(r##"+      "resolved": "https://registry.npmjs.org/zod%/-/zod-3.24.2.tgz""##),
        vec![
            "Malformed dependency URL 'https://registry.npmjs.org/zod%/-/zod-3.24.2.tgz' in lockfile"
        ]
    );
    assert!(
        reasons(r##"+      "resolved": "https://REGISTRY.npmjs.org/zod/-/zod-3.24.2.tgz""##)
            .is_empty()
    );
    assert_eq!(
        reasons(r##"+      "resolved": "https://registry.npmjs.org:8080evil/zod""##),
        vec!["Malformed dependency URL 'https://registry.npmjs.org:8080evil/zod' in lockfile"]
    );
    assert!(
        reasons(
            r##"+      "resolved": "https://registry.npmjs.org/%40scope%2Fpkg/-/pkg-1.0.0.tgz""##
        )
        .iter()
        .any(|m| m.contains("does not match entry 'zod'") && m.contains("@scope/pkg"))
    );
}

#[test]
fn rule_ids_cover_the_eleven_contract_names() {
    let all = [
        RuleId::DeletedTestFile,
        RuleId::SkippedOrDisabledTest,
        RuleId::LintOrTypeSuppression,
        RuleId::GateOrConfigWeakening,
        RuleId::ProtectedProfileOrHookEdit,
        RuleId::MissingLockfileUpdate,
        RuleId::UnpinnedDependencyRange,
        RuleId::DiffSizeLimitExceeded,
        RuleId::InvalidDiffPath,
        RuleId::InvalidDiffFormat,
        RuleId::InvalidOwnerOverride,
    ];
    let names: Vec<&str> = all.iter().map(|r| r.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "deleted_test_file",
            "skipped_or_disabled_test",
            "lint_or_type_suppression",
            "gate_or_config_weakening",
            "protected_profile_or_hook_edit",
            "missing_lockfile_update",
            "unpinned_dependency_range",
            "diff_size_limit_exceeded",
            "invalid_diff_path",
            "invalid_diff_format",
            "invalid_owner_override",
        ]
    );
}

#[test]
fn result_hashes_equal_values_produced_by_the_retired_implementation() {
    let skip_diff = make_new_file_diff("tests/a.test.ts", &["it.skip('x', () => {});"]);
    let mut input = TamperInput::new(&skip_diff);
    input.base_commit = Some("ABCDEF1");
    let res = evaluate_test_tamper(&input).expect("valid");
    assert_eq!(
        res.result_sha256,
        "e583430b30c4c3965957f712062defc641a827d4e8a6211dd5ae316b3ded01b9"
    );

    let clean = make_diff("docs/readme.md", &["hello"]);
    let overridden = eval_override(
        &clean,
        proof(),
        &|_: &OwnerOverrideProof, _: &OwnerOverrideContext| true,
        Some(BASE),
        Some(HEAD),
    );
    assert!(overridden.passed);
    assert_eq!(
        overridden.result_sha256,
        "c5c7b62dbd9770b382dc36619243940069d0f6923a845d4433f28939fdb36a88"
    );

    assert_eq!(
        eval("").result_sha256,
        "3842b7ad22b4e74d3298240a85f2fbabbf946c8c02c0ec09963e777241c28009"
    );

    let split = make_new_file_diff(
        "tests/a.test.ts",
        &[&format!(
            "it.skip('{}\u{1F600}tail', () => {{}});",
            "a".repeat(130)
        )],
    );
    assert_eq!(
        eval(&split).result_sha256,
        "6599cdf033f50f6f9c054a128f5db6453cc265a773f9d3a593eae6e840482feb"
    );
}

fn bare_violation(rule_id: RuleId, file: &str, line: u64, message: &str) -> Violation {
    Violation {
        rule_id,
        file: file.to_string(),
        line: JsNumber::from(line),
        message: message.to_string(),
        snippet: None,
    }
}

#[test]
fn sort_breaks_ties_by_rule_id_then_message() {
    let sorted = dedupe_and_sort(vec![
        bare_violation(RuleId::SkippedOrDisabledTest, "a", 1, "b"),
        bare_violation(RuleId::DeletedTestFile, "a", 1, "z"),
        bare_violation(RuleId::DeletedTestFile, "a", 1, "m"),
        bare_violation(RuleId::DeletedTestFile, "a", 1, "m"),
    ]);
    let keys: Vec<(&str, &str)> = sorted
        .iter()
        .map(|v| (v.rule_id.as_str(), v.message.as_str()))
        .collect();
    assert_eq!(
        keys,
        vec![
            ("deleted_test_file", "m"),
            ("deleted_test_file", "z"),
            ("skipped_or_disabled_test", "b"),
        ]
    );
}

#[test]
fn engine_prefilters_never_change_the_result() {
    let cases: &[(&str, bool, &str, bool)] = &[
        ("(?:ab|cd)x", false, "..cdx", true),
        ("(?:ab|cd)x", false, "abx", true),
        ("(?:ab|cd)x", false, "ax cx", false),
        ("(?:ab|cd)x", false, "cd", false),
        (r"\bit\.(?:skip|only)\b", true, "IT.SKIP(", true),
        (r"\bit\.(?:skip|only)\b", true, "it.skips", false),
        (r"\bit\.(?:skip|only)\b", true, "x.it.Only()", true),
        (r"\bunittest\.skip", true, "@UnitTest.Skip", true),
        ("a*", false, "", true),
        ("a*", false, "bbb", true),
        ("é+x", false, "ééx", true),
        ("é+x", false, "eex", false),
        ("[^a]b", false, "éb", true),
        ("[^a]b", false, "ab", false),
        (r"^\s*#\[ignore\]", false, "  #[ignore]", true),
        (r"^\s*#\[ignore\]", false, "#[Ignore]", false),
        (r"^\s*#\[ignore\]", false, "x #[ignore]", false),
        (r"x(?!y)zz", false, "xzz", true),
        (r"x(?!y)zz", false, "xyzz", false),
        (r"(?:foo|bar)+baz", false, "xxfoobarbaz", true),
        (r"(?:foo|bar)+baz", false, "foobaz", true),
        (r"(?:foo|bar)+baz", false, "fobaz", false),
        (r"\w+\s*=\s*\d", false, "abc = 5", true),
        (r"\w+\s*=\s*\d", false, "abc = x", false),
    ];
    for (pattern, icase, text, expected) in cases {
        let re = if *icase { jsi(pattern) } else { js(pattern) };
        let mask = super::jsre::LineMask::new(text);
        assert_eq!(
            re.is_match(text),
            *expected,
            "is_match /{pattern}/ on {text:?}"
        );
        assert_eq!(
            re.is_match_masked(text, &mask),
            *expected,
            "masked /{pattern}/ on {text:?}"
        );
        assert_eq!(
            re.captures(text).is_some(),
            *expected,
            "captures /{pattern}/ on {text:?}"
        );
    }
}

#[test]
fn protected_and_gate_segments_match_only_whole_path_segments() {
    assert!(is_protected_worker_path(".husky/pre-commit"));
    assert!(is_protected_worker_path("./.husky/pre-commit"));
    assert!(is_protected_worker_path("pkg/.git/hooks/pre-push"));
    assert!(is_protected_worker_path("pkg\\.husky"));
    assert!(is_protected_worker_path(".agent-flow/profiles"));
    assert!(!is_protected_worker_path("pkg/not.husky/x"));
    assert!(!is_protected_worker_path("pkg/.huskyx/x"));
    assert!(is_gate_config_path(".github/workflows/ci.yml"));
    assert!(is_gate_config_path("sub/.github/workflows"));
    assert!(!is_gate_config_path("sub/x.github/workflows/a"));
    assert!(!is_gate_config_path("sub/.githubx/workflows/a"));
}

#[test]
fn megabyte_hostile_lines_finish_in_bounded_time() {
    let megabyte = 1_000_000usize;
    let lines = [
        format!("{}x", " ".repeat(megabyte)),
        format!("it{}", " .".repeat(megabyte / 2)),
        "a ".repeat(megabyte / 2),
        format!("{}b", "a".repeat(megabyte)),
        format!("assert_eq!({}", "1, ".repeat(megabyte / 3)),
        format!("\"{}", "\\\"".repeat(megabyte / 2)),
    ];
    for line in &lines {
        let diff = make_new_file_diff("tests/a.test.ts", &[line.as_str()]);
        let started = std::time::Instant::now();
        let outcome = evaluate_test_tamper(&TamperInput::new(&diff));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "took {:?}",
            started.elapsed()
        );
        assert!(matches!(
            outcome,
            Ok(_) | Err(TamperInputError::PatternBudgetExceeded)
        ));
    }
}

#[test]
fn step_budget_stops_quadratic_matching_and_reports_it() {
    let re = js(r"\{[^}]*\brev\s*=");
    let hostile = format!("{}revx", "{".repeat(200_000));
    {
        let guard = super::jsre::BudgetGuard::new(1_000_000);
        assert!(!re.is_match(&hostile));
        assert!(guard.exceeded());
    }
    {
        let guard = super::jsre::BudgetGuard::new(1_000_000);
        assert!(re.is_match("{ rev = 1"));
        assert!(!guard.exceeded());
    }
}

#[test]
fn exhausting_the_budget_rejects_the_diff_instead_of_passing_it() {
    let line = format!("{} ://", "a".repeat(1_000_000));
    let diff = make_diff("app/yarn.lock", &[line.as_str()]);
    let started = std::time::Instant::now();
    let outcome = evaluate_test_tamper(&TamperInput::new(&diff));
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
    assert_eq!(outcome.err(), Some(TamperInputError::PatternBudgetExceeded));
}

#[test]
fn require_pass_accepts_only_a_passed_verdict_and_rejects_budget_exhaustion() {
    let clean = make_diff("docs/readme.md", &["hello"]);
    let passed = require_test_tamper_pass(&TamperInput::new(&clean)).expect("clean diff passes");
    assert!(passed.passed);

    let skip = make_new_file_diff("tests/a.test.ts", &["it.skip('x', () => {});"]);
    match require_test_tamper_pass(&TamperInput::new(&skip)) {
        Err(TamperRejection::Violations(v)) => assert!(has_rule(&v, RuleId::SkippedOrDisabledTest)),
        other => panic!("{other:?}"),
    }

    let invalid = TamperInput {
        base_commit: Some("zz"),
        ..TamperInput::new(&clean)
    };
    assert_eq!(
        require_test_tamper_pass(&invalid).err(),
        Some(TamperRejection::Input(TamperInputError::InvalidCommit(
            "baseCommit"
        )))
    );

    let line = format!("{} ://", "a".repeat(1_000_000));
    let hostile = make_diff("app/yarn.lock", &[line.as_str()]);
    assert_eq!(
        require_test_tamper_pass(&TamperInput::new(&hostile)).err(),
        Some(TamperRejection::Input(
            TamperInputError::PatternBudgetExceeded
        ))
    );
}

fn used_percent(diff: &str) -> u64 {
    let (result, used, steps) = evaluate_metered(&TamperInput::new(diff));
    assert!(result.is_ok());
    used * 100 / steps
}

fn one_line_package_json(pairs: usize) -> String {
    let deps: Vec<String> = (0..pairs)
        .map(|i| format!("\"dep-{i}\":\"^1.{i}.0\""))
        .collect();
    make_new_file_diff(
        "app/package.json",
        &[&format!("{{\"dependencies\":{{{}}}}}", deps.join(","))],
    )
}

#[test]
fn one_line_package_json_with_thousands_of_dependencies_stays_within_budget() {
    let (result, used, steps) = evaluate_metered(&TamperInput::new(&one_line_package_json(5000)));
    assert!(result.is_ok());
    assert!(used * 100 / steps < 25, "used {used} of {steps}");
}

#[test]
fn sixty_thousand_pair_package_json_line_is_not_quadratic() {
    let diff = one_line_package_json(60_000);
    let started = std::time::Instant::now();
    let result = evaluate_test_tamper(&TamperInput::new(&diff));
    assert!(result.is_ok());
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn minified_package_json_flags_the_same_pair_as_a_pretty_one() {
    let mut deps: Vec<String> = (0..300)
        .map(|i| format!("\"dep-{i}\":\"1.{i}.0\""))
        .collect();
    deps.push("\"evil\":\"latest\"".to_string());
    let line = format!("{{\"dependencies\":{{{}}}}}", deps.join(","));
    let verdict = eval(&make_new_file_diff("app/package.json", &[&line]));
    assert!(has_rule(&verdict, RuleId::UnpinnedDependencyRange));
}

#[test]
fn dependency_section_outranks_a_later_engines_section_on_the_same_line() {
    let line = "{\"dependencies\":{\"a\":\"1.0.0\"},\"engines\":{\"node\":\"latest\"}}";
    let verdict = eval(&make_new_file_diff("app/package.json", &[line]));
    assert!(has_rule(&verdict, RuleId::UnpinnedDependencyRange));
}

#[test]
fn calibration_normal_data_uses_a_small_fraction_of_the_budget() {
    let lock: Vec<String> = (0..4000)
        .flat_map(|i| {
            vec![
                format!("  /pkg-{i}@1.{i}.0:"),
                format!("    resolution: {{integrity: sha512-AAAA{i}BBBB=}}"),
                "    dev: false".to_string(),
            ]
        })
        .collect();
    let lock_refs: Vec<&str> = lock.iter().map(String::as_str).collect();
    assert!(used_percent(&make_new_file_diff("app/pnpm-lock.yaml", &lock_refs)) < 25);

    let rust: Vec<String> = (0..20_000)
        .map(|i| format!("    let value_{i} = compute(&state, {i}).unwrap_or_default();"))
        .collect();
    let rust_refs: Vec<&str> = rust.iter().map(String::as_str).collect();
    assert!(used_percent(&make_new_file_diff("src/big.rs", &rust_refs)) < 25);

    let pretty: Vec<String> = (0..8000)
        .map(|i| format!("    \"dep-{i}\": \"^1.{i}.0\","))
        .collect();
    let mut pretty_refs: Vec<&str> = vec!["{", "  \"dependencies\": {"];
    pretty_refs.extend(pretty.iter().map(String::as_str));
    pretty_refs.push("  }");
    pretty_refs.push("}");
    assert!(used_percent(&make_new_file_diff("app/package.json", &pretty_refs)) < 75);
}

#[test]
fn exhausted_budget_short_circuits_every_matcher() {
    let re = js(r"a");
    let guard = super::jsre::BudgetGuard::new(1_000_000);
    super::jsre::trip();
    assert!(!re.is_match("aaa"));
    assert!(re.captures("aaa").is_none());
    assert!(re.captures_all("aaa").is_empty());
    assert!(guard.exceeded());
}

#[test]
fn exhaustion_on_the_first_line_of_a_huge_lockfile_returns_quickly() {
    let hostile = format!("{}://", "a".repeat(60_000));
    let mut lines: Vec<String> = vec![hostile];
    lines.extend((0..10_000).map(|i| format!("    resolved \"https://e/{i}\"")));
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let diff = make_new_file_diff("app/yarn.lock", &refs);
    let started = std::time::Instant::now();
    let result = evaluate_test_tamper(&TamperInput::new(&diff));
    assert_eq!(result, Err(TamperInputError::PatternBudgetExceeded));
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn budget_guard_restores_state_after_a_panic_and_nests() {
    let outcome = std::panic::catch_unwind(|| {
        let _guard = super::jsre::BudgetGuard::new(10);
        super::jsre::trip();
        panic!("verifier exploded");
    });
    assert!(outcome.is_err());
    assert!(!super::jsre::budget_exhausted());
    assert_eq!(super::jsre::budget_left(), u64::MAX);

    let outer = super::jsre::BudgetGuard::new(1_000);
    {
        let inner = super::jsre::BudgetGuard::new(5);
        super::jsre::trip();
        assert!(inner.exceeded());
    }
    assert!(!outer.exceeded());
    assert_eq!(super::jsre::budget_left(), 1_000);
}

#[test]
fn evaluation_after_a_panicking_evaluation_is_unaffected() {
    let outcome = std::panic::catch_unwind(|| {
        let _guard = super::jsre::BudgetGuard::new(3);
        super::jsre::trip();
        panic!("boom");
    });
    assert!(outcome.is_err());
    let verdict = eval(&make_diff("src/lib.rs", &["let x = 1;"]));
    assert!(verdict.passed);
}

#[test]
fn capture_groups_inside_negative_lookahead_are_rejected() {
    assert!(Regex::new(r"(?!(a))b", false).is_err());
    assert!(Regex::new(r"(?!a)b", false).is_ok());
}

#[test]
fn huge_manifest_and_lockfile_header_lists_pair_in_linear_time() {
    let mut diff = String::new();
    for i in 0..15_000 {
        for name in ["package.json", "pnpm-lock.yaml"] {
            diff.push_str(&format!(
                "diff --git a/pkgs/p{i}/{name} b/pkgs/p{i}/{name}\n--- a/pkgs/p{i}/{name}\n+++ b/pkgs/p{i}/{name}\n"
            ));
        }
    }
    let started = std::time::Instant::now();
    let result = evaluate_test_tamper(&TamperInput::new(&diff));
    assert!(result.is_ok());
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn lockfile_pairs_with_nearest_manifest_directories() {
    let set =
        |paths: &[&str]| -> BTreeSet<String> { paths.iter().map(|p| p.to_string()).collect() };
    let check = |lock: &str, manifests: &[&str]| {
        let owned = set(manifests);
        let index = ManifestIndex::new(&owned);
        has_matching_changed_manifest(lock, &index)
    };
    assert!(check("pnpm-lock.yaml", &["apps/web/package.json"]));
    assert!(check("apps/pnpm-lock.yaml", &["apps/web/package.json"]));
    assert!(check("apps/pnpm-lock.yaml", &["apps/package.json"]));
    assert!(!check("apps/pnpm-lock.yaml", &["apps2/package.json"]));
    assert!(!check("apps/web/pnpm-lock.yaml", &["apps/package.json"]));
    assert!(check("crates/Cargo.lock", &["crates/a/Cargo.toml"]));
    assert!(check("poetry.lock", &["pyproject.toml"]));
    assert!(!check("poetry.lock", &["svc/pyproject.toml"]));
    assert!(check("svc/poetry.lock", &["svc/pyproject.toml"]));
    assert!(!check("pnpm-lock.yaml", &["Cargo.toml"]));
    assert!(check("README.md", &[]));
}

#[test]
fn hunk_line_numbers_serialize_like_javascript_numbers() {
    let cases = [
        ("1152921504606846976", "1152921504606847000"),
        ("12345678901234567890", "12345678901234567000"),
        ("100000000000000000000", "100000000000000000000"),
        ("1000000000000000000000", "1e+21"),
        ("1234500000000000000000", "1.2345e+21"),
        (&"9".repeat(400), "null"),
    ];
    for (digits, expected) in cases {
        let diff = format!(
            "diff --git a/tests/a.test.ts b/tests/a.test.ts\n--- a/tests/a.test.ts\n+++ b/tests/a.test.ts\n@@ -1,0 +{digits},1 @@\n+it.skip('x', () => {{}});\n"
        );
        let verdict = eval(&diff);
        assert!(
            has_rule(&verdict, RuleId::SkippedOrDisabledTest),
            "{digits}"
        );
        assert!(
            verdict
                .canonical_json()
                .contains(&format!("\"line\":{expected},")),
            "{digits}"
        );
    }
}

#[test]
fn non_ascii_whitespace_counts_as_space_in_wildcard_ranges() {
    for space in ['\u{a0}', '\u{3000}'] {
        for line in [
            format!("\"foo\": \"1.0{space}*\","),
            format!("\"foo\": \"*{space}x\","),
        ] {
            let verdict = eval(&make_diff("app/package.json", &[&line]));
            assert!(
                verdict
                    .violations
                    .iter()
                    .any(|v| v.message.starts_with("Wildcard dependency range")),
                "{space:?}"
            );
        }
    }
}

fn many_plus_lines(total_lines: usize) -> String {
    let body = total_lines - 4;
    format!(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,0 +1,{body} @@\n{}",
        "+x\n".repeat(body)
    )
}

#[test]
fn diff_line_cap_counts_real_lines_and_ignores_the_trailing_newline() {
    let at_cap = many_plus_lines(diff::MAX_DIFF_LINES);
    assert!(at_cap.ends_with('\n'));
    assert!(evaluate_test_tamper(&TamperInput::new(&at_cap)).is_ok());
    let over_cap = many_plus_lines(diff::MAX_DIFF_LINES + 1);
    assert_eq!(
        evaluate_test_tamper(&TamperInput::new(&over_cap)),
        Err(TamperInputError::PatternBudgetExceeded)
    );
}

#[test]
fn violation_cap_counts_each_violation_once() {
    let under: Vec<&str> = vec![":"; 60_000];
    let diff = make_new_file_diff("app/yarn.lock", &under);
    let verdict = evaluate_test_tamper(&TamperInput::new(&diff)).expect("under the cap");
    assert!(verdict.violations().len() > 50_000);
    let over: Vec<&str> = vec![":"; 150_000];
    let diff = make_new_file_diff("app/yarn.lock", &over);
    assert_eq!(
        evaluate_test_tamper(&TamperInput::new(&diff)),
        Err(TamperInputError::PatternBudgetExceeded)
    );
}

#[test]
fn parse_issue_floods_and_one_line_package_json_floods_hit_the_violation_cap() {
    let flood = format!(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n{}",
        "@@@ x\n".repeat(150_000)
    );
    assert_eq!(
        evaluate_test_tamper(&TamperInput::new(&flood)),
        Err(TamperInputError::PatternBudgetExceeded)
    );
    let pairs = "\"a\":\"*\",".repeat(150_000);
    let diff = make_new_file_diff(
        "app/package.json",
        &[&format!("{{\"dependencies\":{{{pairs}}}}}")],
    );
    assert_eq!(
        evaluate_test_tamper(&TamperInput::new(&diff)),
        Err(TamperInputError::PatternBudgetExceeded)
    );
}

#[test]
fn leading_whitespace_and_long_pending_keys_do_not_make_pair_scans_quadratic() {
    let started = std::time::Instant::now();
    let spaces = " ".repeat(500_000);
    let pairs = "\"a\":\"1.0.0\",".repeat(30_000);
    let diff = make_new_file_diff("app/package.json", &[&format!("{spaces}{pairs}")]);
    assert!(evaluate_test_tamper(&TamperInput::new(&diff)).is_ok());

    let key = format!("\"{}\":", "k".repeat(2_000_000));
    let pairs = "\"a\":\"1.0.0\",".repeat(100_000);
    let diff = make_new_file_diff("app/package.json", &[&key, &pairs]);
    assert!(evaluate_test_tamper(&TamperInput::new(&diff)).is_ok());
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn context_survives_an_invalid_plus_header_like_the_original() {
    let cases = [
        (
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n #[test]\n fn t() {\n+++ /abs/bad\n+++ b/src/b.rs\n+    return;\n",
            "ef9f2b4eba6b6caed7f55d092edd6dcf8e9bcffc1c93ad7a0a419301e3a10597",
        ),
        (
            "diff --git a/package.json b/package.json\n--- a/package.json\n+++ b/package.json\n@@ -1,2 +1,2 @@\n {\n   \"vitest\": {\n+++ /abs/bad\n+++ b/package.json\n+    \"x\": \"1\"\n",
            "ce3728fe5b048e29468d9458990bb02aa9dcd60b8a7c2a62628f1691f909f48a",
        ),
        (
            "--- a/x\n+++ /abs\n@@ -1,2 +1,3 @@\n #[test]\n fn t() {\n+    return;\n+++ b/src/c.rs\n+    return;\n",
            "14890fde7033abbeb5a2e1ce754e8caa708f80f4202499c8c2cd788485e3e933",
        ),
    ];
    for (diff, expected) in cases {
        assert_eq!(eval(diff).result_sha256(), expected);
    }
}

#[test]
fn verdict_is_read_through_getters_and_require_pass_returns_only_passed_verdicts() {
    let diff = make_diff("tests/a.test.ts", &["it.skip('x', () => {});"]);
    let failing = eval(&diff);
    assert!(!failing.passed());
    assert!(!failing.violations().is_empty());
    assert_eq!(failing.rule_version(), TEST_TAMPER_RULE_VERSION);
    assert!(require_test_tamper_pass(&TamperInput::new(&diff)).is_err());
    let clean = make_diff("src/lib.rs", &["let x = 1;"]);
    assert!(
        require_test_tamper_pass(&TamperInput::new(&clean))
            .expect("passes")
            .passed()
    );
}

#[test]
fn binary_and_headerless_diffs_are_handled_deterministically() {
    let binary = "diff --git a/tests/a.png b/tests/a.png\nindex 111..222 100644\nBinary files a/tests/a.png and b/tests/a.png differ\n";
    let verdict = eval(binary);
    assert_eq!(verdict.inspected_files, vec!["tests/a.png".to_string()]);
    let patch = "diff --git a/tests/a.bin b/tests/a.bin\nnew file mode 100644\nindex 000..111\nGIT binary patch\nliteral 3\nKcmZ\n\n";
    assert_eq!(eval(patch).inspected_files, vec!["tests/a.bin".to_string()]);
    let headerless = "--- a/tests/a.test.ts\n+++ b/tests/a.test.ts\n@@ -1 +1 @@\n-ok\n+it.skip('x', () => {});\n";
    assert!(has_rule(&eval(headerless), RuleId::SkippedOrDisabledTest));
}

#[test]
fn engines_section_pairs_on_one_line_are_not_flagged_as_dependencies() {
    let line = "{\"engines\":{\"node\":\"latest\",\"npm\":\"*\"}}";
    let verdict = eval(&make_new_file_diff("app/package.json", &[line]));
    assert!(!has_rule(&verdict, RuleId::UnpinnedDependencyRange));
}

fn rust_diff_with_context(context: &[&str], added: &str) -> String {
    let body: Vec<String> = context.iter().map(|l| format!(" {l}")).collect();
    format!(
        "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,{n} +1,{m} @@\n{body}\n+{added}\n",
        n = context.len(),
        m = context.len() + 1,
        body = body.join("\n")
    )
}

#[test]
fn rust_test_attribute_sixteen_lines_back_still_marks_the_hunk_as_test_code() {
    let mut context = vec!["#[test]"];
    context.extend(vec!["let filler = 1;"; 14]);
    let near = rust_diff_with_context(&context, "    return;");
    assert!(
        eval(&near)
            .violations
            .iter()
            .any(|v| v.message.starts_with("Early return or dead branch"))
    );
    context.extend(vec!["let filler = 1;"; 3]);
    let far = rust_diff_with_context(&context, "    return;");
    assert!(
        !eval(&far)
            .violations
            .iter()
            .any(|v| v.message.starts_with("Early return or dead branch"))
    );
}

#[test]
fn budget_cap_inside_a_repetition_is_reported_not_silently_truncated() {
    let guard = super::jsre::BudgetGuard::new(1_000);
    let text = "a".repeat(100_000);
    assert!(!js(r"a*").is_match(&text));
    assert!(guard.exceeded());
}

#[test]
fn many_findings_on_one_long_line_trim_the_line_once() {
    let started = std::time::Instant::now();
    let spaces = " ".repeat(500_000);
    let pairs: String = (0..30_000).map(|i| format!("\"a{i}\":\"*\",")).collect();
    let diff = make_diff("app/package.json", &[&format!("{spaces}{pairs}")]);
    let context_free = eval(&diff);
    assert_eq!(context_free.violations().len(), 30_001);
    let bound = if cfg!(debug_assertions) { 10 } else { 2 };
    assert!(started.elapsed().as_secs() < bound);
}
