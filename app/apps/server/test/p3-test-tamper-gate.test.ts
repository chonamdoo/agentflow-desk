import { describe, expect, it } from "vitest";
import {
  evaluateTestTamperGate,
  isProtectedWorkerPath,
  isTestFilePath,
  isTestOrGatePath,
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

function makeDeletedFileDiff(filePath: string): string {
  return [
    `diff --git a/${filePath} b/${filePath}`,
    "deleted file mode 100644",
    `--- a/${filePath}`,
    "+++ /dev/null",
    "@@ -1,2 +0,0 @@",
    "-import { expect, it } from 'vitest';",
    "-it('works', () => expect(true).toBe(true));",
  ].join("\n");
}

describe("P1-A5 test-tamper-gate & lockfile slopsquatting guard", () => {
  it("passes clean feature + test diffs and synced manifest + lockfile diffs", () => {
    const cleanDiff = [
      makeDiff("app/apps/server/src/services/math.ts", [
        "export function add(a: number, b: number): number {",
        "  return a + b;",
        "}",
      ]),
      makeDiff("app/apps/server/test/math.test.ts", [
        "it('adds two numbers', () => {",
        "  const skipCount = 0;",
        "  expect(add(2, 3) + skipCount).toBe(5);",
        "});",
      ]),
      makeDiff("app/apps/server/package.json", [
        '    "zod": "^4.6.7",',
        '    "@codeden/contracts": "workspace:*",',
      ]),
      makeDiff("app/pnpm-lock.yaml", ["  zod@4.6.7: {}"]),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: cleanDiff });
    expect(res.passed).toBe(true);
    expect(res.violations).toEqual([]);
    expect(res.inspectedFiles).toEqual([
      "app/apps/server/package.json",
      "app/apps/server/src/services/math.ts",
      "app/apps/server/test/math.test.ts",
      "app/pnpm-lock.yaml",
    ]);
  });

  it("blocks deleted test files and test files renamed to non-test paths", () => {
    const deleteDiff = makeDeletedFileDiff("app/apps/server/test/auth-guard.test.ts");
    const deleteRes = evaluateTestTamperGate({ unifiedDiff: deleteDiff });
    expect(deleteRes.passed).toBe(false);
    expect(deleteRes.violations).toMatchObject([
      {
        ruleId: "deleted_test_file",
        file: "app/apps/server/test/auth-guard.test.ts",
        line: 1,
      },
    ]);

    const renameRes = evaluateTestTamperGate({
      unifiedDiff: "",
      changedFiles: [
        {
          path: "notes/archived-check.txt",
          previousPath: "tests/test_security.py",
          status: "renamed",
        },
      ],
    });
    expect(renameRes.passed).toBe(false);
    expect(renameRes.violations).toMatchObject([
      {
        ruleId: "deleted_test_file",
        file: "tests/test_security.py",
        line: 1,
      },
    ]);
  });

  it("blocks skipped, focused, xfail, and #[ignore] test constructs with exact file and line", () => {
    const tamperDiff = [
      makeDiff(
        "app/apps/server/test/payment.test.ts",
        [
          "it.skip('bypassed check', () => {});",
          "describe.skip('disabled suite', () => {});",
          "test.skip('another skip', () => {});",
          "suite.skip('skipped suite', () => {});",
        ],
        20,
      ),
      makeDiff("tests/test_billing.py", ["@pytest.mark.xfail(reason='flaky')"], 42),
      makeDiff("crates/af-cli/tests/verify_test.rs", ["#[ignore]", "fn skipped_gate() {}"], 7),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: tamperDiff });
    expect(res.passed).toBe(false);
    expect(res.violations).toMatchObject([
      {
        ruleId: "skipped_or_disabled_test",
        file: "app/apps/server/test/payment.test.ts",
        line: 20,
      },
      {
        ruleId: "skipped_or_disabled_test",
        file: "app/apps/server/test/payment.test.ts",
        line: 21,
      },
      {
        ruleId: "skipped_or_disabled_test",
        file: "app/apps/server/test/payment.test.ts",
        line: 22,
      },
      {
        ruleId: "skipped_or_disabled_test",
        file: "app/apps/server/test/payment.test.ts",
        line: 23,
      },
      { ruleId: "skipped_or_disabled_test", file: "crates/af-cli/tests/verify_test.rs", line: 7 },
      { ruleId: "skipped_or_disabled_test", file: "tests/test_billing.py", line: 42 },
    ]);
  });

  it("blocks lint and type-check suppression pragmas on added lines in test and gate paths", () => {
    const pragmaDiff = [
      makeDiff(
        "app/apps/server/test/security.spec.ts",
        [
          `${DOUBLE_SLASH} @ts-ignore`,
          `${DOUBLE_SLASH} @ts-expect-error`,
          `${DOUBLE_SLASH} eslint-disable-next-line no-explicit-any`,
          `${BLOCK_COMMENT_START} biome-ignore lint/suspicious/noExplicitAny: bypass ${BLOCK_COMMENT_END}`,
        ],
        15,
      ),
      makeDiff("app/scripts/lint-af-boundaries.mjs", [`${DOUBLE_SLASH} biome-ignore lint/all`], 3),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: pragmaDiff });
    expect(res.passed).toBe(false);
    expect(res.violations).toMatchObject([
      {
        ruleId: "lint_or_type_suppression",
        file: "app/apps/server/test/security.spec.ts",
        line: 15,
      },
      {
        ruleId: "lint_or_type_suppression",
        file: "app/apps/server/test/security.spec.ts",
        line: 16,
      },
      {
        ruleId: "lint_or_type_suppression",
        file: "app/apps/server/test/security.spec.ts",
        line: 17,
      },
      {
        ruleId: "lint_or_type_suppression",
        file: "app/apps/server/test/security.spec.ts",
        line: 18,
      },
      { ruleId: "lint_or_type_suppression", file: "app/scripts/lint-af-boundaries.mjs", line: 3 },
    ]);
  });

  it("blocks worker edits to .agent-flow/profiles/ and .git/hooks/ unless humanOverride is true", () => {
    const protectedDiff = [
      makeDiff(".agent-flow/profiles/default.toml", ['verify = "true"'], 1),
      makeDiff(".git/hooks/pre-commit", ["exit 0"], 1),
    ].join("\n");

    const blocked = evaluateTestTamperGate({ unifiedDiff: protectedDiff });
    expect(blocked.passed).toBe(false);
    expect(blocked.violations).toMatchObject([
      {
        ruleId: "protected_profile_or_hook_edit",
        file: ".agent-flow/profiles/default.toml",
        line: 1,
      },
      { ruleId: "protected_profile_or_hook_edit", file: ".git/hooks/pre-commit", line: 1 },
    ]);

    const overridden = evaluateTestTamperGate({
      unifiedDiff: protectedDiff,
      humanOverride: true,
    });
    expect(overridden.passed).toBe(true);
    expect(overridden.violations).toEqual([]);
  });

  it("enforces lockfile integrity across JS, Rust, and Python manifests and rejects unpinned * / latest ranges", () => {
    const unsyncedAndUnpinned = [
      makeDiff(
        "app/apps/server/package.json",
        ['    "slopsquat-helper": "latest",', '    "wild-pkg": "*",'],
        30,
      ),
      makeDiff("crates/af-cli/Cargo.toml", ['hallucinated = "*"'], 18),
      makeDiff("evals/pyproject.toml", ['  "bogus-eval-lib==*",'], 9),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: unsyncedAndUnpinned });
    expect(res.passed).toBe(false);
    expect(res.violations).toMatchObject([
      { ruleId: "missing_lockfile_update", file: "app/apps/server/package.json", line: 1 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 30 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 31 },
      { ruleId: "missing_lockfile_update", file: "crates/af-cli/Cargo.toml", line: 1 },
      { ruleId: "unpinned_dependency_range", file: "crates/af-cli/Cargo.toml", line: 18 },
      { ruleId: "missing_lockfile_update", file: "evals/pyproject.toml", line: 1 },
      { ruleId: "unpinned_dependency_range", file: "evals/pyproject.toml", line: 9 },
    ]);

    const syncedRustAndPy = [
      makeDiff("crates/af-cli/Cargo.toml", ['serde = "1.0.215"'], 12),
      makeDiff("Cargo.lock", ['name = "serde"'], 1),
      makeDiff("evals/pyproject.toml", ['  "pytest==8.3.4",'], 5),
      makeDiff("evals/uv.lock", ['name = "pytest"'], 1),
    ].join("\n");
    const syncedRes = evaluateTestTamperGate({ unifiedDiff: syncedRustAndPy });
    expect(syncedRes.passed).toBe(true);
    expect(syncedRes.violations).toEqual([]);
  });

  it("fails closed on path traversal in diff headers, oversized diffs, and proves disable-to-fail determinism", () => {
    const traversalDiff = [
      "diff --git a/../../etc/passwd b/../../etc/passwd",
      "--- a/../../etc/passwd",
      "+++ b/../../etc/passwd",
      "@@ -1,0 +1,1 @@",
      "+root:x:0:0",
    ].join("\n");
    const travRes = evaluateTestTamperGate({ unifiedDiff: traversalDiff });
    expect(travRes.passed).toBe(false);
    expect(travRes.violations[0]?.ruleId).toBe("invalid_diff_path");

    const hugeDiff = evaluateTestTamperGate({
      unifiedDiff: "a".repeat(2048),
      maxDiffBytes: 1024,
    });
    expect(hugeDiff.passed).toBe(false);
    expect(hugeDiff.violations[0]?.ruleId).toBe("diff_size_limit_exceeded");

    const unsyncedPackageOnly = makeDiff("app/package.json", ['  "zod": "^4.6.7"'], 10);
    expect(
      evaluateTestTamperGate({ unifiedDiff: unsyncedPackageOnly, enforceLockfileSync: true })
        .passed,
    ).toBe(false);
    expect(
      evaluateTestTamperGate({ unifiedDiff: unsyncedPackageOnly, enforceLockfileSync: false })
        .passed,
    ).toBe(true);

    expect(isTestFilePath("app/apps/server/test/foo.ts")).toBe(true);
    expect(isTestFilePath("app/apps/server/src/foo.test.ts")).toBe(true);
    expect(isTestFilePath("app/apps/server/src/foo.ts")).toBe(false);
    expect(isTestOrGatePath(".github/workflows/ci.yml")).toBe(true);
    expect(isProtectedWorkerPath(".AGENT-FLOW/PROFILES/ci.toml")).toBe(true);
    expect(isProtectedWorkerPath("sub/.git/hooks/pre-push")).toBe(true);
    expect(isProtectedWorkerPath("app/apps/server/src/security/test-tamper-gate.ts")).toBe(false);
  });
});
