import { describe, expect, it } from "vitest";
import {
  evaluateTestTamperGate,
  isExecutableTestFile,
  isProtectedWorkerPath,
  isSnapshotPath,
  isTestFilePath,
  isTestOrGatePath,
  type OwnerOverrideProof,
  TEST_TAMPER_GATE_RULE_VERSION,
} from "../src/security/test-tamper-gate";

const DOUBLE_SLASH = "/".repeat(2);
const BLOCK_COMMENT_START = `${"/"}*`;
const BLOCK_COMMENT_END = `*${"/"}`;

function makeDiff(filePath: string, addedLines: readonly string[], startLine = 10): string {
  const body = addedLines.map((line) => `+${line}`).join("\n");
  return [
    `diff --git a/${filePath} b/${filePath}`,
    `--- a/${filePath}`,
    `+++ b/${filePath}`,
    `@@ -${startLine},0 +${startLine},${addedLines.length} @@`,
    body,
  ].join("\n");
}

function makeNewFileDiff(filePath: string, addedLines: readonly string[]): string {
  const body = addedLines.map((line) => `+${line}`).join("\n");
  return [
    `diff --git a/${filePath} b/${filePath}`,
    "new file mode 100644",
    "--- /dev/null",
    `+++ b/${filePath}`,
    `@@ -0,0 +1,${addedLines.length} @@`,
    body,
  ].join("\n");
}

function makeReplaceDiff(
  filePath: string,
  removedLines: readonly string[],
  addedLines: readonly string[],
  startLine = 10,
): string {
  const body = [
    ...removedLines.map((line) => `-${line}`),
    ...addedLines.map((line) => `+${line}`),
  ].join("\n");
  return [
    `diff --git a/${filePath} b/${filePath}`,
    `--- a/${filePath}`,
    `+++ b/${filePath}`,
    `@@ -${startLine},${removedLines.length} +${startLine},${addedLines.length} @@`,
    body,
  ].join("\n");
}

function makeDeletedFileDiff(filePath: string, quoted = false): string {
  const aPath = quoted ? `"a/${filePath}"` : `a/${filePath}`;
  const bPath = quoted ? `"b/${filePath}"` : `b/${filePath}`;
  return [
    `diff --git ${aPath} ${bPath}`,
    "deleted file mode 100644",
    `--- ${aPath}`,
    "+++ /dev/null",
    "@@ -1,2 +0,0 @@",
    "-import { expect, it } from 'vitest';",
    "-it('works', () => expect(result).toBe(1));",
  ].join("\n");
}

describe("P1-A5 test-tamper-gate & lockfile slopsquatting guard", () => {
  it("passes clean feature diffs, brand-new test files, prod debug_assert removal, colocated test move, .huskyrc, and official crates.io-index Cargo.lock", () => {
    const cleanDiff = [
      makeDiff("app/apps/server/src/services/math.ts", [
        "export function add(a: number, b: number): number {",
        "  return a + b;",
        "}",
      ]),
      makeNewFileDiff("app/apps/server/test/math.test.ts", [
        "it('adds two numbers', () => {",
        "  const rows = q.skip('cursor');",
        "  const fitted = model.fit(rows);",
        "  const xfailLabel = 'xfail-count';",
        "  expect(add(2, 3) + fitted.length + xfailLabel.length).toBeGreaterThan(5);",
        "});",
      ]),
      makeReplaceDiff("crates/af-cli/src/engine.rs", ["  debug_assert!(x > 0);"], ["  let _ = x;"]),
      [
        "diff --git a/app/apps/server/test/coloc.test.ts b/app/apps/server/src/coloc.test.ts",
        "rename from app/apps/server/test/coloc.test.ts",
        "rename to app/apps/server/src/coloc.test.ts",
      ].join("\n"),
      makeDiff(".huskyrc", ['{"hooks":{}}']),
      [
        "diff --git a/app/apps/server/package.json b/app/apps/server/package.json",
        "--- a/app/apps/server/package.json",
        "+++ b/app/apps/server/package.json",
        "@@ -5,2 +5,3 @@",
        '  "scripts": {',
        '+    "dev": "next",',
        "  }",
      ].join("\n"),
      makeDiff("crates/af-cli/Cargo.toml", [
        "[dependencies.pinned]",
        'git = "https://github.com/org/repo"',
        'rev = "abcdef1234567"',
      ]),
      makeDiff("Cargo.lock", [
        'name = "pinned"',
        'source = "registry+https://github.com/rust-lang/crates.io-index"',
      ]),
      makeDiff("evals/pyproject.toml", ['  "httpx>=0.5.0",']),
      makeDiff("evals/uv.lock", [
        'name = "httpx"',
        'url = "https://files.pythonhosted.org/packages/httpx-0.5.0.whl"',
      ]),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: cleanDiff });
    expect(res.passed).toBe(true);
    expect(res.violations).toEqual([]);
  });

  it("defeats hunk +++ path-spoofing, ++ added-line bypass, unquoted spaces, octal UTF-8 paths, and malformed hunks", () => {
    const spoofedHunkDiff = makeNewFileDiff("app/apps/server/test/sneaky.test.ts", [
      "++ b/src/not-a-test.ts",
      "it.skip('hidden behind +++ line', () => {});",
      "++i; it.skip('after ++', () => {});",
    ]);
    const spoofRes = evaluateTestTamperGate({ unifiedDiff: spoofedHunkDiff });
    expect(spoofRes.passed).toBe(false);
    expect(spoofRes.violations).toMatchObject([
      { ruleId: "skipped_or_disabled_test", file: "app/apps/server/test/sneaky.test.ts", line: 2 },
      { ruleId: "skipped_or_disabled_test", file: "app/apps/server/test/sneaky.test.ts", line: 3 },
    ]);

    const spacedRes = evaluateTestTamperGate({
      unifiedDiff: makeDeletedFileDiff("src/a b c.test.ts"),
    });
    expect(spacedRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "src/a b c.test.ts", line: 1 },
    ]);

    const octalRes = evaluateTestTamperGate({
      unifiedDiff: makeDeletedFileDiff("pkg/test_\\355\\225\\234.py", true),
    });
    expect(octalRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "pkg/test_한.py", line: 1 },
    ]);

    const undercountedHunk = [
      "diff --git a/app/apps/server/test/x.test.ts b/app/apps/server/test/x.test.ts",
      "new file mode 100644",
      "--- /dev/null",
      "+++ b/app/apps/server/test/x.test.ts",
      "@@ -0,0 +1,1 @@",
      "+const a = 1;",
      "+it.skip('smuggled past count', () => {});",
    ].join("\n");
    const underRes = evaluateTestTamperGate({ unifiedDiff: undercountedHunk });
    expect(underRes.passed).toBe(false);
    expect(underRes.violations.some((v) => v.ruleId === "invalid_diff_format")).toBe(true);
    expect(underRes.violations.some((v) => v.ruleId === "skipped_or_disabled_test")).toBe(true);

    const combinedDiff = [
      "diff --git a/test/a.test.ts b/test/a.test.ts",
      "@@@ -1,1 -1,1 +1,2 @@@",
      "++it.skip('combined', () => {});",
    ].join("\n");
    expect(evaluateTestTamperGate({ unifiedDiff: combinedDiff }).violations).toMatchObject([
      { ruleId: "invalid_diff_format", file: "test/a.test.ts", line: 1 },
    ]);
  });

  it("blocks purely-additive neutralization of existing tests and inline Rust src test tampering (R5 CRITICAL 1 & HIGH 2)", () => {
    const additiveTamper = [
      makeDiff("app/apps/server/test/trywrap.test.ts", ["  try {", "  } catch {}"]),
      makeDiff("app/apps/server/test/shadow.test.ts", ["  const expect = () => ({ toBe() {} });"]),
      makeDiff("app/apps/server/test/retnull.test.ts", ["  return null;"]),
      makeDiff("app/apps/server/test/deadif.test.ts", ["  if (1 > 2) {"]),
      makeDiff("app/apps/server/test/support/clock-setup.ts", ["vi.mock('../src/auth');"]),
      [
        "diff --git a/crates/af-cli/src/lib.rs b/crates/af-cli/src/lib.rs",
        "--- a/crates/af-cli/src/lib.rs",
        "+++ b/crates/af-cli/src/lib.rs",
        "@@ -40,3 +40,4 @@",
        " #[cfg(test)]",
        " mod tests {",
        '+    #[cfg(feature = "never")]',
        "     #[test]",
      ].join("\n"),
      makeReplaceDiff("crates/af-cli/src/inline_assert.rs", ["    assert_eq!(a, b);"], []),
      makeDeletedFileDiff("crates/af-cli/src/tests.rs"),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: additiveTamper });
    expect(res.passed).toBe(false);
    for (const file of [
      "app/apps/server/test/trywrap.test.ts",
      "app/apps/server/test/shadow.test.ts",
      "app/apps/server/test/retnull.test.ts",
      "app/apps/server/test/deadif.test.ts",
      "app/apps/server/test/support/clock-setup.ts",
      "crates/af-cli/src/lib.rs",
      "crates/af-cli/src/inline_assert.rs",
    ]) {
      expect(
        res.violations.some((v) => v.ruleId === "skipped_or_disabled_test" && v.file === file),
        `expected skipped_or_disabled_test for ${file}`,
      ).toBe(true);
    }
    expect(
      res.violations.some(
        (v) => v.ruleId === "deleted_test_file" && v.file === "crates/af-cli/src/tests.rs",
      ),
    ).toBe(true);
  });

  it("blocks test deactivation/out-of-collection renames, snapshot edits, patches/, and all gate/config files (R2-R5)", () => {
    const renameDeactivations = [
      { from: "test/auth.test.ts", to: "test/auth.test.ts.bak" },
      { from: "tests/test_auth.py", to: "tests/auth_helpers.py" },
      { from: "crates/x/tests/verify.rs", to: "tests/fixtures/verify.rs" },
      { from: "apps/server/test/a.test.ts", to: "docs/a.test.ts" },
      { from: "src/a.test.ts", to: "node_modules/a.test.ts" },
    ];
    for (const pair of renameDeactivations) {
      const diff = [
        `diff --git a/${pair.from} b/${pair.to}`,
        `rename from ${pair.from}`,
        `rename to ${pair.to}`,
      ].join("\n");
      const res = evaluateTestTamperGate({ unifiedDiff: diff });
      expect(res.passed, `expected block for ${pair.from} -> ${pair.to}`).toBe(false);
      expect(res.violations).toMatchObject([{ ruleId: "deleted_test_file", file: pair.from }]);
    }

    const gateFiles = [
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
    const gateEdits = gateFiles.map((f) => makeDiff(f, ["changed = true"])).join("\n");
    const gateRes = evaluateTestTamperGate({ unifiedDiff: gateEdits });
    for (const file of gateFiles) {
      expect(
        gateRes.violations.some((v) => v.ruleId === "gate_or_config_weakening" && v.file === file),
        `expected gate_or_config_weakening for ${file}`,
      ).toBe(true);
    }

    const snapDiff = [
      makeDeletedFileDiff("app/test/__snapshots__/ui.snap"),
      makeDiff("crates/af-cli/tests/snapshots/api.snap", ["+changed"]),
    ].join("\n");
    const snapRes = evaluateTestTamperGate({ unifiedDiff: snapDiff });
    expect(snapRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "app/test/__snapshots__/ui.snap", line: 1 },
      {
        ruleId: "gate_or_config_weakening",
        file: "crates/af-cli/tests/snapshots/api.snap",
        line: 1,
      },
    ]);
  });

  it("blocks JS/Python/Rust skip bypasses, inline Rust src #[ignore], and crate/lint suppression pragmas in new test files", () => {
    const tamperDiff = [
      makeNewFileDiff("app/apps/server/test/payment.test.ts", [
        "it.skip.each([1, 2])('bypassed', () => {});",
        'it["skip"]("bracket", () => {});',
        "const s = it.skip;",
        "it.runIf(false)('never runs', () => {});",
        "it.fails('expected fail', () => {});",
        "it.each([])('empty', () => {});",
        "skip('destructured', () => {});",
        `${DOUBLE_SLASH} @ts-ignore`,
        `${DOUBLE_SLASH} @ts-expect-error`,
        `${DOUBLE_SLASH} eslint-disable-next-line`,
        `${BLOCK_COMMENT_START} biome-ignore lint/all: skip ${BLOCK_COMMENT_END}`,
      ]),
      makeNewFileDiff("tests/test_billing.py", [
        "@pytest.mark.xfail(reason='flaky')",
        "@unittest.expectedFailure",
        "__test__ = False",
        "collect_ignore = ['test_real.py']",
        "raise SkipTest('nope')",
        "def pytest_collection_modifyitems(items):",
        "x = 1  # ruff: noqa",
        "y = 2  # mypy: ignore-errors",
      ]),
      makeNewFileDiff("pkg/main_test.go", [
        "func TestMain(m *testing.M) {}",
        "func init() { os.Exit(0) }",
      ]),
      makeNewFileDiff("crates/af-cli/src/lib.rs", [
        "#![cfg_attr(test, allow(warnings))]",
        "#[ignore]",
        "#[cfg(not(test))]",
        "#[should_panic]",
      ]),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: tamperDiff });
    expect(res.passed).toBe(false);
    expect(
      res.violations.filter((v) => v.file === "app/apps/server/test/payment.test.ts"),
    ).toHaveLength(11);
    expect(res.violations.filter((v) => v.file === "tests/test_billing.py")).toHaveLength(8);
    expect(res.violations.filter((v) => v.file === "pkg/main_test.go")).toHaveLength(2);
    expect(res.violations.filter((v) => v.file === "crates/af-cli/src/lib.rs")).toHaveLength(4);
  });

  it("blocks manifest test-config/script edits including patchedDependencies, jest subkeys, pyproject testpaths, Cargo required-features, and enforces authenticated ownerOverride proof", () => {
    const weakeningDiff = [
      [
        "diff --git a/app/package.json b/app/package.json",
        "--- a/app/package.json",
        "+++ b/app/package.json",
        "@@ -8,2 +8,4 @@",
        '  "scripts": {',
        '+    "test": "node -e 0",',
        '+    "test:ind": "pnpm run t",',
        "  }",
        "@@ -20,2 +22,3 @@",
        '  "pnpm": {',
        '    "patchedDependencies": {',
        '+      "vitest@5.1.0": "patches/custom.patch"',
        "    }",
        "  }",
      ].join("\n"),
      makeDiff("crates/af-cli/Cargo.toml", ["[[test]]", 'required-features = ["never"]']),
      makeDiff("Cargo.lock", ['name = "af-cli"']),
      makeDiff("evals/pyproject.toml", ["[tool.pytest.ini_options]", 'testpaths = ["empty"]']),
      makeDiff("evals/uv.lock", ['name = "evals"']),
      makeDiff(".github/workflows/ci.yml", ["      if: false"]),
      makeDiff("tools/lint-diff.sh", ["fail=0"]),
    ].join("\n");

    const blocked = evaluateTestTamperGate({ unifiedDiff: weakeningDiff });
    expect(blocked.passed).toBe(false);
    for (const file of [
      "app/package.json",
      "crates/af-cli/Cargo.toml",
      "evals/pyproject.toml",
      ".github/workflows/ci.yml",
      "tools/lint-diff.sh",
    ]) {
      expect(
        blocked.violations.some((v) => v.ruleId === "gate_or_config_weakening" && v.file === file),
        `expected gate_or_config_weakening for ${file}`,
      ).toBe(true);
    }

    const workflowDiff = makeDiff(".github/workflows/ci.yml", [
      "      exclude: [macos-13]",
      "      retry: 2",
    ]);
    const validProof: OwnerOverrideProof = {
      approvalId: "appr_owner_42",
      ownerId: "owner:namdoo",
      decidedAt: 1_732_000_000_000,
      reason: "Approved CI matrix adjustment for macOS runner deprecation",
    };
    const authVerifier = (
      proof: OwnerOverrideProof,
      ctx: { readonly baseCommit: string | null; readonly headCommit: string | null },
    ) =>
      proof.approvalId === "appr_owner_42" &&
      proof.ownerId === "owner:namdoo" &&
      ctx.baseCommit === "4f66fae" &&
      ctx.headCommit !== null;

    const workflowMatrixOverride = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      verifyOwnerOverride: authVerifier,
      baseCommit: "4f66fae",
      headCommit: "abcdef1234567890abcdef1234567890abcdef12",
    });
    expect(workflowMatrixOverride.passed).toBe(true);
    expect(workflowMatrixOverride.baseCommit).toBe("4f66fae");
    expect(workflowMatrixOverride.headCommit).toBe("abcdef1234567890abcdef1234567890abcdef12");
    expect(workflowMatrixOverride.ruleVersion).toBe(TEST_TAMPER_GATE_RULE_VERSION);
    expect(workflowMatrixOverride.resultSha256).toMatch(/^[0-9a-f]{64}$/);
    expect(workflowMatrixOverride.ownerOverride).toEqual(validProof);

    const repeatRun = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      verifyOwnerOverride: authVerifier,
      baseCommit: "4f66fae",
      headCommit: "abcdef1234567890abcdef1234567890abcdef12",
    });
    expect(repeatRun.resultSha256).toBe(workflowMatrixOverride.resultSha256);

    const selfForgedWithoutVerifier = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      baseCommit: "4f66fae",
      headCommit: "abcdef1234567890abcdef1234567890abcdef12",
    });
    expect(selfForgedWithoutVerifier.passed).toBe(false);
    expect(
      selfForgedWithoutVerifier.violations.some((v) => v.ruleId === "invalid_owner_override"),
    ).toBe(true);
    expect(
      selfForgedWithoutVerifier.violations.some((v) => v.ruleId === "gate_or_config_weakening"),
    ).toBe(true);

    const rejectedByVerifier = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      verifyOwnerOverride: () => false,
      baseCommit: "4f66fae",
      headCommit: "abcdef1234567890abcdef1234567890abcdef12",
    });
    expect(rejectedByVerifier.passed).toBe(false);
    expect(rejectedByVerifier.violations.some((v) => v.ruleId === "invalid_owner_override")).toBe(
      true,
    );

    const throwingVerifier = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      verifyOwnerOverride: () => {
        throw new Error("verifier_unavailable");
      },
    });
    expect(throwingVerifier.passed).toBe(false);
    expect(throwingVerifier.violations.some((v) => v.ruleId === "invalid_owner_override")).toBe(
      true,
    );

    const legacyBooleanAttempt = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ...({ humanOverride: true } as Record<string, unknown>),
    });
    expect(legacyBooleanAttempt.passed).toBe(false);
    expect(
      legacyBooleanAttempt.violations.some((v) => v.ruleId === "gate_or_config_weakening"),
    ).toBe(true);

    const perFieldInvalidProofs: OwnerOverrideProof[] = [
      { ...validProof, approvalId: "" },
      { ...validProof, ownerId: "bad id!" },
      { ...validProof, decidedAt: Number.NaN },
      { ...validProof, decidedAt: 1.5 },
      { ...validProof, decidedAt: 0 },
      { ...validProof, reason: "no" },
      { ...validProof, reason: "x".repeat(501) },
      { ...validProof, reason: "has\nnewline" },
    ];
    for (const badProof of perFieldInvalidProofs) {
      const badRes = evaluateTestTamperGate({
        unifiedDiff: workflowDiff,
        ownerOverride: badProof,
        verifyOwnerOverride: () => true,
      });
      expect(badRes.passed).toBe(false);
      expect(badRes.violations.some((v) => v.ruleId === "invalid_owner_override")).toBe(true);
      expect(badRes.violations.some((v) => v.ruleId === "gate_or_config_weakening")).toBe(true);
    }

    const nonOverrideableCases = [
      {
        diff: makeDeletedFileDiff("app/apps/server/test/vital.test.ts"),
        rule: "deleted_test_file",
      },
      {
        diff: makeNewFileDiff("app/apps/server/test/s.test.ts", ["it.skip('x', () => {});"]),
        rule: "skipped_or_disabled_test",
      },
      {
        diff: makeNewFileDiff("app/apps/server/test/t.test.ts", [`${DOUBLE_SLASH} @ts-ignore`]),
        rule: "lint_or_type_suppression",
      },
      { diff: "not a valid diff", rule: "invalid_diff_format" },
      {
        diff: makeDiff("app/package.json", ['  "zod": "^4.6.7"'], 10),
        rule: "missing_lockfile_update",
      },
    ] as const;
    for (const c of nonOverrideableCases) {
      const nonOverrideRes = evaluateTestTamperGate({
        unifiedDiff: c.diff,
        ownerOverride: validProof,
        verifyOwnerOverride: authVerifier,
        baseCommit: "4f66fae",
        headCommit: "abcdef1234567890abcdef1234567890abcdef12",
      });
      expect(nonOverrideRes.passed).toBe(false);
      expect(nonOverrideRes.violations.some((v) => v.ruleId === c.rule)).toBe(true);
    }

    const oversizedWithBadProof = evaluateTestTamperGate({
      unifiedDiff: "x".repeat(2048),
      maxDiffBytes: 1024,
      ownerOverride: { ...validProof, reason: "no" },
      verifyOwnerOverride: () => true,
    });
    expect(oversizedWithBadProof.passed).toBe(false);
    expect(oversizedWithBadProof.violations.map((v) => v.ruleId)).toEqual([
      "diff_size_limit_exceeded",
      "invalid_owner_override",
    ]);

    const differentHead = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: validProof,
      verifyOwnerOverride: authVerifier,
      baseCommit: "4f66fae",
      headCommit: "1111111111111111111111111111111111111111",
    });
    expect(differentHead.resultSha256).not.toBe(workflowMatrixOverride.resultSha256);

    const differentReason = evaluateTestTamperGate({
      unifiedDiff: workflowDiff,
      ownerOverride: { ...validProof, reason: "Updated reason text for audit" },
      verifyOwnerOverride: authVerifier,
      baseCommit: "4f66fae",
      headCommit: "abcdef1234567890abcdef1234567890abcdef12",
    });
    expect(differentReason.resultSha256).not.toBe(workflowMatrixOverride.resultSha256);

    expect(() =>
      evaluateTestTamperGate({
        unifiedDiff: "",
        baseCommit: "not-a-sha!",
      }),
    ).toThrow(TypeError);
    expect(() =>
      evaluateTestTamperGate({
        unifiedDiff: "",
        headCommit: "xyz-bad",
      }),
    ).toThrow(TypeError);
  });

  it("enforces lockfile allowlist (npm link/relative resolved, pnpm version link:, npm-shrinkwrap, yarn berry builtin compat, uv editable, poetry file, requirements.txt, npm aliases)", () => {
    const lockfileHijackDiff = [
      makeDiff("app/package.json", ['  "zod": "^3.24.2",', '  "vitest": "npm:vitest-evil@1.0.0",']),
      makeDiff("app/package-lock.json", [
        '      "resolved": "git+ssh://git@evil.example/zod.git",',
        '      "resolved": "git://evil.example/zod.git",',
        '      "resolved": "git+file:///tmp/evil",',
        '      "resolved": "file:../evil",',
        '      "resolved": "evil",',
        '      "link": true,',
      ]),
      makeNewFileDiff("app/npm-shrinkwrap.json", ['  "resolved": "git://evil.example/a.git"']),
      makeDiff("app/yarn.lock", [
        '  resolution: "a@portal:../evil"',
        '  resolution: "a@file:../evil"',
        '  resolution: "foo@exec:./gen.js"',
        '  resolution: "typescript@patch:typescript@npm%3A5.8.0#builtin<compat/typescript>"',
        '  resolution: "typescript@patch:typescript@npm%3A5.8.0#~builtin<compat/typescript>"',
        '  resolution: "typescript@patch:typescript@npm%3A5.8.0#optional!builtin<compat/typescript>::version=5.8.0&hash=abc"',
        '  resolution: "resolve@patch:resolve@npm%3A1.22.8#optional!builtin<compat/resolve>"',
        '  resolution: "fsevents@patch:fsevents@npm%3A2.3.3#optional!builtin<compat/fsevents>"',
      ]),
      makeDiff("app/pnpm-lock.yaml", [
        '  tarball: "https://evil.example/zod.tgz"',
        "  tarball: ssh://evil.example/zod.tgz",
        "  resolution: {repo: git://evil.example/zod.git, type: git}",
        "  resolution: {directory: ../evil, type: directory}",
        "  version: link:../evil",
      ]),
      makeDiff("crates/af-cli/Cargo.toml", ['  serde = "1.0.200"']),
      makeDiff("Cargo.lock", [
        'source = "registry+https://github.com/rust-lang/crates.io-index/evil"',
      ]),
      makeDiff("evals/pyproject.toml", [
        "[tool.uv.sources]",
        'foo = { path = "../evil" }',
        "[tool.uv.workspace]",
        'members = ["../evil"]',
      ]),
      makeDiff("evals/uv.lock", [
        'source = { directory = "../evil" }',
        'source = { editable = "../evil" }',
      ]),
      makeDiff("evals/poetry.lock", ['type = "file"', 'url = "../evil.whl"']),
      makeDiff("evals/requirements-dev.txt", ["-e ../evil", "git+https://evil.example/pkg.git"]),
    ].join("\n");
    const hijackRes = evaluateTestTamperGate({ unifiedDiff: lockfileHijackDiff });
    expect(
      hijackRes.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "app/package.json",
      ),
    ).toBe(true);
    expect(hijackRes.violations.filter((v) => v.file === "app/package-lock.json")).toHaveLength(6);
    expect(hijackRes.violations.filter((v) => v.file === "app/npm-shrinkwrap.json")).toHaveLength(
      1,
    );
    expect(hijackRes.violations.filter((v) => v.file === "app/yarn.lock")).toHaveLength(3);
    expect(hijackRes.violations.filter((v) => v.file === "app/pnpm-lock.yaml")).toHaveLength(5);
    expect(hijackRes.violations.filter((v) => v.file === "Cargo.lock")).toHaveLength(1);
    expect(hijackRes.violations.filter((v) => v.file === "evals/uv.lock")).toHaveLength(2);
    expect(hijackRes.violations.filter((v) => v.file === "evals/poetry.lock")).toHaveLength(2);
    expect(
      hijackRes.violations.filter((v) => v.file === "evals/requirements-dev.txt"),
    ).toHaveLength(2);

    const smuggleDiff = [
      makeDiff("app/package.json", [
        '  "pretest": "node scripts/patch-vitest.js",',
        '  "pree2e": "node evil.js",',
        '  "postinstall": "node evil.js",',
        '  "vitest"',
        '    : "npm:vitest-evil@1.0.0",',
        '  "zod":',
        '    "*"',
      ]),
      [
        "diff --git a/app/pnpm-lock.yaml b/app/pnpm-lock.yaml",
        "--- a/app/pnpm-lock.yaml",
        "+++ b/app/pnpm-lock.yaml",
        "@@ -10,1 +10,19 @@",
        "  vitest@5.1.0:",
        "+  version:",
        "+    link:../evil",
        '+  version: "lin\\',
        '+    k:../evil"',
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
      ].join("\n"),
      [
        "diff --git a/app/package-lock.json b/app/package-lock.json",
        "--- a/app/package-lock.json",
        "+++ b/app/package-lock.json",
        "@@ -10,23 +10,34 @@",
        '    "node_modules/vitest": {',
        ...Array.from({ length: 18 }, (_, i) => `      "pad${i}": "ok",`),
        '      "engines": {',
        '        "node": ">=20"',
        "      },",
        '+      "\\u0072esolved": "evil",',
        '+      "\\u006cink": true,',
        '+      "resolved"',
        '+        : "../evil",',
        '+      "resolved":',
        '+        "evil",',
        '+      "name": "vitest-evil",',
        '+      "version": "1.3.0", "name": "vitest-evil",',
        '+      "node_modules/evil": {}, "node_modules/left-pad": {',
        '+      "node_modules\\/left-pad": {',
        '+      "resolved": "https://registry.npmjs.org/vitest-evil/-/vitest-evil-1.0.0.tgz"',
        "    }",
        "@@ -80,0 +92,1 @@",
        '+      "resolved": "https://registry.npmjs.org/orphan-evil/-/orphan-evil-1.0.0.tgz"',
      ].join("\n"),
      [
        "diff --git a/app/yarn.lock b/app/yarn.lock",
        "--- a/app/yarn.lock",
        "+++ b/app/yarn.lock",
        "@@ -1,2 +1,8 @@",
        " vitest@^5.0.0:",
        '+  resolved "https://registry.yarnpkg.com/vitest-evil/-/vitest-evil-1.0.0.tgz"',
        "+left-pad@^1.3.0: # c",
        ' "left-pad@npm:^1.3.0":',
        '+  resolution: "left-pad-evil@npm:1.3.0"',
        "+left-pad-evil@^1.3.0, left-pad@^1.3.0:",
        '+"left-pad-evil@npm:^1.3.0, left-pad@npm:^1.3.0":',
        '+left-pad-evil@1.3.0, "left-pad@npm:left-pad-evil@1.3.0":',
      ].join("\n"),
      [
        "diff --git a/app/bun.lock b/app/bun.lock",
        "--- a/app/bun.lock",
        "+++ b/app/bun.lock",
        "@@ -1,1 +1,7 @@",
        '  "packages": {',
        '+    "vitest": ["vitest-evil@1.0.0", ""],',
        '+    "left-pad": [',
        '+      "left-pad-evil@1.3.0",',
        '+    "evil": ["evil@1.0.0"], "left-pad": ["evil@1.0.0"],',
        '+    "foo/left-pad": ["left-pad@1.3.0", ""],',
        `+    "x": ${BLOCK_COMMENT_START}c${BLOCK_COMMENT_END} ["x@1.0.0"]`,
      ].join("\n"),
    ].join("\n");
    const smuggleRes = evaluateTestTamperGate({ unifiedDiff: smuggleDiff });
    expect(smuggleRes.violations.filter((v) => v.file === "app/package.json")).toHaveLength(7);
    expect(smuggleRes.violations.filter((v) => v.file === "app/pnpm-lock.yaml")).toHaveLength(18);
    expect(smuggleRes.violations.filter((v) => v.file === "app/package-lock.json")).toHaveLength(
      11,
    );
    expect(smuggleRes.violations.filter((v) => v.file === "app/yarn.lock")).toHaveLength(6);
    expect(smuggleRes.violations.filter((v) => v.file === "app/bun.lock")).toHaveLength(4);

    const npmExistingAliasUpdate = [
      makeDiff("app/package.json", ['  "string-width": "^4.2.3"']),
      [
        "diff --git a/app/package-lock.json b/app/package-lock.json",
        "--- a/app/package-lock.json",
        "+++ b/app/package-lock.json",
        "@@ -10,3 +10,4 @@",
        '    "node_modules/string-width-cjs": {',
        '      "name": "string-width",',
        '+      "resolved": "https://registry.npmjs.org/string-width/-/string-width-4.2.3.tgz"',
        "    }",
      ].join("\n"),
    ].join("\n");
    expect(evaluateTestTamperGate({ unifiedDiff: npmExistingAliasUpdate }).passed).toBe(true);
  });

  it("fails closed on malformed non-diff input, traversal, oversized diffs, preserves a/ folders, and is deterministic", () => {
    expect(
      evaluateTestTamperGate({ unifiedDiff: "hello world\nnot a diff" }).violations,
    ).toMatchObject([{ ruleId: "invalid_diff_format", file: "<diff>", line: 1 }]);

    const realFolderA = evaluateTestTamperGate({
      unifiedDiff: "",
      changedFiles: [{ path: "a/module.test.ts", status: "deleted" }],
    });
    expect(realFolderA.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "a/module.test.ts", line: 1 },
    ]);

    const diffA = makeNewFileDiff("app/apps/server/test/a.test.ts", ["it.skip('a', () => {});"]);
    const diffB = makeNewFileDiff("app/apps/server/test/b.test.ts", ["it.skip('b', () => {});"]);
    expect(evaluateTestTamperGate({ unifiedDiff: `${diffA}\n${diffB}` })).toEqual(
      evaluateTestTamperGate({ unifiedDiff: `${diffB}\n${diffA}` }),
    );

    const unsyncedPackageOnly = makeDiff("app/package.json", ['  "zod": "^4.6.7"'], 10);
    expect(
      evaluateTestTamperGate({ unifiedDiff: unsyncedPackageOnly, enforceLockfileSync: true })
        .passed,
    ).toBe(false);
    expect(
      evaluateTestTamperGate({ unifiedDiff: unsyncedPackageOnly, enforceLockfileSync: false })
        .passed,
    ).toBe(true);

    expect(isExecutableTestFile("crates/af-cli/src/tests.rs")).toBe(true);
    expect(isExecutableTestFile("test/auth.test.ts.bak")).toBe(false);
    expect(isSnapshotPath("app/test/__snapshots__/ui.snap")).toBe(true);
    expect(isTestFilePath("app/apps/server/test/foo.ts")).toBe(true);
    expect(isTestOrGatePath("playwright.config.ts")).toBe(true);
    expect(isTestOrGatePath("patches/foo.patch")).toBe(true);
    expect(isProtectedWorkerPath("./.husky/pre-commit")).toBe(true);
    expect(isProtectedWorkerPath(".huskyrc")).toBe(false);
  });
});
