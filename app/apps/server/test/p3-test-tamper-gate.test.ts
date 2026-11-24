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
    "-it('works', () => expect(true).toBe(true));",
  ].join("\n");
}

describe("P1-A5 test-tamper-gate & lockfile slopsquatting guard", () => {
  it("passes clean feature + test diffs, non-dep scripts/publishConfig, and synced manifest + lockfile diffs", () => {
    const cleanDiff = [
      makeDiff("app/apps/server/src/services/math.ts", [
        "export function add(a: number, b: number): number {",
        "  return a + b;",
        "}",
      ]),
      makeDiff("app/apps/server/test/math.test.ts", [
        "it('adds two numbers', () => {",
        "  const skipCount = stream.skip(3);",
        "  const xfailLabel = 'xfail-count';",
        "  expect(add(2, 3) + skipCount + xfailLabel.length).toBeGreaterThan(5);",
        "});",
      ]),
      [
        "diff --git a/app/apps/server/package.json b/app/apps/server/package.json",
        "--- a/app/apps/server/package.json",
        "+++ b/app/apps/server/package.json",
        "@@ -5,2 +5,6 @@",
        '  "scripts": {',
        '+    "dev": "next",',
        "  }",
        '  "dependencies": {',
        '+    "zod": "^4.6.7",',
        '+    "@codeden/contracts": "workspace:*",',
        "  }",
      ].join("\n"),
      makeDiff("app/pnpm-lock.yaml", ["  zod@4.6.7: {}"]),
      makeDiff("evals/pyproject.toml", ['  "httpx>=0.5.0",']),
      makeDiff("evals/uv.lock", ['name = "httpx"']),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: cleanDiff });
    expect(res.passed).toBe(true);
    expect(res.violations).toEqual([]);
  });

  it("defeats hunk +++ path-spoofing, ++ added-line bypass, unquoted spaces, and octal UTF-8 paths (C1-C3)", () => {
    const spoofedHunkDiff = makeDiff(
      "app/apps/server/test/sneaky.test.ts",
      [
        "++ b/src/not-a-test.ts",
        "it.skip('hidden behind +++ line', () => {});",
        "++i; it.skip('after ++', () => {});",
      ],
      10,
    );
    const spoofRes = evaluateTestTamperGate({ unifiedDiff: spoofedHunkDiff });
    expect(spoofRes.passed).toBe(false);
    expect(spoofRes.violations).toMatchObject([
      { ruleId: "skipped_or_disabled_test", file: "app/apps/server/test/sneaky.test.ts", line: 11 },
      { ruleId: "skipped_or_disabled_test", file: "app/apps/server/test/sneaky.test.ts", line: 12 },
    ]);

    const spacedDelete = makeDeletedFileDiff("src/a b c.test.ts");
    const spacedRes = evaluateTestTamperGate({ unifiedDiff: spacedDelete });
    expect(spacedRes.passed).toBe(false);
    expect(spacedRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "src/a b c.test.ts", line: 1 },
    ]);

    const octalDelete = makeDeletedFileDiff("pkg/test_\\355\\225\\234.py", true);
    const octalRes = evaluateTestTamperGate({ unifiedDiff: octalDelete });
    expect(octalRes.passed).toBe(false);
    expect(octalRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "pkg/test_한.py", line: 1 },
    ]);
  });

  it("blocks deleted test files, symlink/type-change test replacement, and header/entry test renames", () => {
    const headerRenameDiff = [
      "diff --git a/tests/test_auth.py b/docs/notes.txt",
      "similarity index 100%",
      "rename from tests/test_auth.py",
      "rename to docs/notes.txt",
    ].join("\n");
    expect(evaluateTestTamperGate({ unifiedDiff: headerRenameDiff }).violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "tests/test_auth.py", line: 1 },
    ]);

    const symlinkReplaceDiff = [
      "diff --git a/app/apps/server/test/auth.test.ts b/app/apps/server/test/auth.test.ts",
      "old mode 100644",
      "new mode 120000",
      "--- a/app/apps/server/test/auth.test.ts",
      "+++ b/app/apps/server/test/auth.test.ts",
      "@@ -1,1 +1,1 @@",
      "-it('real', () => {});",
      "+/dev/null",
    ].join("\n");
    expect(evaluateTestTamperGate({ unifiedDiff: symlinkReplaceDiff }).violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "app/apps/server/test/auth.test.ts", line: 1 },
    ]);

    const typeChangedRes = evaluateTestTamperGate({
      unifiedDiff: "",
      changedFiles: [{ path: "app/apps/server/test/guard.test.ts", status: "type_changed" }],
    });
    expect(typeChangedRes.violations).toMatchObject([
      { ruleId: "deleted_test_file", file: "app/apps/server/test/guard.test.ts", line: 1 },
    ]);
  });

  it("blocks JS/Python/Rust skip bypasses, indirect/bracket skip, and crate/lint suppression pragmas", () => {
    const tamperDiff = [
      makeDiff(
        "app/apps/server/test/payment.test.ts",
        [
          "it.skip.each([1, 2])('bypassed', () => {});",
          "describe.skip.each([1])('suite', () => {});",
          'it["skip"]("bracket", () => {});',
          "const s = it.skip;",
          "it.runIf(false)('never runs', () => {});",
          "it.fails('expected fail', () => {});",
          `${DOUBLE_SLASH} @ts-ignore`,
          `${DOUBLE_SLASH} @ts-expect-error`,
          `${DOUBLE_SLASH} eslint-disable-next-line`,
          `${BLOCK_COMMENT_START} biome-ignore lint/all: skip ${BLOCK_COMMENT_END}`,
        ],
        20,
      ),
      makeDiff(
        "tests/test_billing.py",
        [
          "@pytest.mark.xfail(reason='flaky')",
          "@unittest.expectedFailure",
          "@unittest.skip('no')",
          "@skip('short')",
          "self.skipTest('runtime')",
          "pytest.importorskip('missing')",
          "x = 1  # noqa",
          "y = 2  # type: ignore",
          "z = 3  # pylint: disable=all",
        ],
        40,
      ),
      makeDiff(
        "crates/af-cli/tests/verify_test.rs",
        [
          "#![allow(warnings)]",
          "#[expect(dead_code)]",
          "#[ignore]",
          "#[cfg_attr(all(), ignore)]",
          "#[cfg(any())]",
        ],
        1,
      ),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: tamperDiff });
    expect(res.passed).toBe(false);
    const byLine = new Map(res.violations.map((v) => [`${v.file}:${v.line}`, v.ruleId]));
    expect(byLine.get("app/apps/server/test/payment.test.ts:20")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:21")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:22")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:23")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:24")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:25")).toBe("skipped_or_disabled_test");
    expect(byLine.get("app/apps/server/test/payment.test.ts:26")).toBe("lint_or_type_suppression");
    expect(byLine.get("app/apps/server/test/payment.test.ts:27")).toBe("lint_or_type_suppression");
    expect(byLine.get("app/apps/server/test/payment.test.ts:28")).toBe("lint_or_type_suppression");
    expect(byLine.get("app/apps/server/test/payment.test.ts:29")).toBe("lint_or_type_suppression");
    expect(byLine.get("tests/test_billing.py:40")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:41")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:42")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:43")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:44")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:45")).toBe("skipped_or_disabled_test");
    expect(byLine.get("tests/test_billing.py:46")).toBe("lint_or_type_suppression");
    expect(byLine.get("tests/test_billing.py:47")).toBe("lint_or_type_suppression");
    expect(byLine.get("tests/test_billing.py:48")).toBe("lint_or_type_suppression");
    expect(byLine.get("crates/af-cli/tests/verify_test.rs:1")).toBe("lint_or_type_suppression");
    expect(byLine.get("crates/af-cli/tests/verify_test.rs:2")).toBe("lint_or_type_suppression");
    expect(byLine.get("crates/af-cli/tests/verify_test.rs:3")).toBe("skipped_or_disabled_test");
    expect(byLine.get("crates/af-cli/tests/verify_test.rs:4")).toBe("skipped_or_disabled_test");
    expect(byLine.get("crates/af-cli/tests/verify_test.rs:5")).toBe("skipped_or_disabled_test");
  });

  it("blocks protected profile/hook edits, symlinks to protected paths, and gate/config weakening unless humanOverride is true", () => {
    const protectedAndGateDiff = [
      makeDiff(".agent-flow/profiles/default.toml", ['verify = "true"'], 1),
      makeDiff(".git/hooks/pre-commit", ["exit 0"], 1),
      makeDiff(".husky/pre-push", ["exit 0"], 1),
      [
        "diff --git a/myhooks b/myhooks",
        "new file mode 120000",
        "--- /dev/null",
        "+++ b/myhooks",
        "@@ -0,0 +1,1 @@",
        "+.git/hooks",
      ].join("\n"),
      makeDiff("vitest.config.ts", ["  passWithNoTests: true,"], 12),
      makeDiff("tsconfig.json", ['  "strict": false,'], 8),
      makeDiff("conftest.py", ["pytest.skip('disabled', allow_module_level=True)"], 2),
      makeDiff("tools/lint-diff.sh", ["exit 0"], 2),
    ].join("\n");

    const blocked = evaluateTestTamperGate({ unifiedDiff: protectedAndGateDiff });
    expect(blocked.passed).toBe(false);
    expect(
      blocked.violations.some(
        (v) =>
          v.ruleId === "protected_profile_or_hook_edit" &&
          v.file === ".agent-flow/profiles/default.toml",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "protected_profile_or_hook_edit" && v.file === ".git/hooks/pre-commit",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "protected_profile_or_hook_edit" && v.file === ".husky/pre-push",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "protected_profile_or_hook_edit" && v.file === "myhooks",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "vitest.config.ts",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "tsconfig.json",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "tools/lint-diff.sh",
      ),
    ).toBe(true);

    const overridden = evaluateTestTamperGate({
      unifiedDiff: makeDiff(".agent-flow/profiles/default.toml", ['verify = "cargo test"'], 1),
      humanOverride: true,
    });
    expect(overridden.passed).toBe(true);
  });

  it("blocks deleted lockfile bypass (C4), npm: alias / remote / inline unpinned ranges, and Cargo/Python slopsquatting", () => {
    const deletedLockfileBypass = [
      makeDiff("app/package.json", ['  "zod": "^4.6.7"'], 10),
      makeDeletedFileDiff("app/pnpm-lock.yaml"),
    ].join("\n");
    const delLockRes = evaluateTestTamperGate({ unifiedDiff: deletedLockfileBypass });
    expect(delLockRes.passed).toBe(false);
    expect(delLockRes.violations).toMatchObject([
      { ruleId: "missing_lockfile_update", file: "app/package.json", line: 1 },
    ]);

    const slopDiff = [
      makeDiff(
        "app/apps/server/package.json",
        [
          '  "dependencies": { "evil": "*" }',
          '  "zod": "npm:evil-zod@latest",',
          '  "remote": "github:evil/pkg",',
        ],
        30,
      ),
      makeDiff("app/pnpm-lock.yaml", ["  evil: {}"]),
      makeDiff(
        "crates/af-cli/Cargo.toml",
        ['dep = { git = "https://github.com/evil/dep" }', 'w = "*"'],
        18,
      ),
      makeDiff("Cargo.lock", ['name = "dep"']),
      [
        "diff --git a/evals/pyproject.toml b/evals/pyproject.toml",
        "--- a/evals/pyproject.toml",
        "+++ b/evals/pyproject.toml",
        "@@ -5,1 +5,3 @@",
        " dependencies = [",
        '+  "bogus-unpinned-lib",',
        '+  "evil-lib==*",',
      ].join("\n"),
      makeDiff("evals/uv.lock", ['name = "bogus"']),
    ].join("\n");

    const slopRes = evaluateTestTamperGate({ unifiedDiff: slopDiff });
    expect(slopRes.passed).toBe(false);
    expect(slopRes.violations).toMatchObject([
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 30 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 31 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 32 },
      { ruleId: "unpinned_dependency_range", file: "crates/af-cli/Cargo.toml", line: 18 },
      { ruleId: "unpinned_dependency_range", file: "crates/af-cli/Cargo.toml", line: 19 },
      { ruleId: "unpinned_dependency_range", file: "evals/pyproject.toml", line: 6 },
      { ruleId: "unpinned_dependency_range", file: "evals/pyproject.toml", line: 7 },
    ]);
  });

  it("fails closed on malformed non-diff input, traversal in rename/headers, oversized diffs, and is order-independent deterministic", () => {
    const garbageRes = evaluateTestTamperGate({ unifiedDiff: "hello world\nnot a diff" });
    expect(garbageRes.passed).toBe(false);
    expect(garbageRes.violations).toMatchObject([
      { ruleId: "invalid_diff_format", file: "<diff>", line: 1 },
    ]);

    const badRename = [
      "diff --git a/src/ok.ts b/src/ok.ts",
      "rename from ../../tests/test_a.py",
      "rename to src/ok.ts",
    ].join("\n");
    const badRenameRes = evaluateTestTamperGate({ unifiedDiff: badRename });
    expect(badRenameRes.passed).toBe(false);
    expect(badRenameRes.violations).toMatchObject([
      { ruleId: "invalid_diff_path", file: "../../tests/test_a.py", line: 1 },
    ]);

    const hugeDiff = evaluateTestTamperGate({
      unifiedDiff: "a".repeat(2048),
      maxDiffBytes: 1024,
    });
    expect(hugeDiff.passed).toBe(false);
    expect(hugeDiff.violations[0]?.ruleId).toBe("diff_size_limit_exceeded");

    const diffA = makeDiff("app/apps/server/test/a.test.ts", ["it.skip('a', () => {});"], 5);
    const diffB = makeDiff("app/apps/server/test/b.test.ts", ["it.skip('b', () => {});"], 8);
    const order1 = evaluateTestTamperGate({ unifiedDiff: `${diffA}\n${diffB}` });
    const order2 = evaluateTestTamperGate({ unifiedDiff: `${diffB}\n${diffA}` });
    expect(order1).toEqual(order2);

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
