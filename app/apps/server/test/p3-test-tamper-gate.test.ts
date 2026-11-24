import { describe, expect, it } from "vitest";
import {
  evaluateTestTamperGate,
  isExecutableTestFile,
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
  it("passes clean feature + test diffs, scripts-only package.json edits, multi-line Cargo git+rev, and synced manifests", () => {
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
      makeDiff("Cargo.lock", ['name = "pinned"']),
      makeDiff("evals/pyproject.toml", ['  "httpx>=0.5.0",']),
      makeDiff("evals/uv.lock", ['name = "httpx"']),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: cleanDiff });
    expect(res.passed).toBe(true);
    expect(res.violations).toEqual([]);
  });

  it("defeats hunk +++ path-spoofing, ++ added-line bypass, unquoted spaces, octal UTF-8 paths, and malformed hunks", () => {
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
      "--- a/app/apps/server/test/x.test.ts",
      "+++ b/app/apps/server/test/x.test.ts",
      "@@ -1,0 +1,1 @@",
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

  it("blocks in-directory test deactivation renames and deleting/renaming gate/config files (R2 CRITICAL 1-2)", () => {
    const renameDeactivations = [
      { from: "test/auth.test.ts", to: "test/auth.test.ts.bak" },
      { from: "tests/test_auth.py", to: "tests/auth_helpers.py" },
      { from: "crates/x/tests/verify.rs", to: "tests/fixtures/verify.rs" },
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

    const gateDeletions = [
      makeDeletedFileDiff("app/vitest.config.ts"),
      makeDeletedFileDiff("tools/lint-diff.sh"),
      makeDeletedFileDiff(".github/workflows/ci.yml"),
      [
        "diff --git a/biome.json b/biome.json.off",
        "rename from biome.json",
        "rename to biome.json.off",
      ].join("\n"),
    ].join("\n");
    const gateRes = evaluateTestTamperGate({ unifiedDiff: gateDeletions });
    expect(gateRes.passed).toBe(false);
    expect(gateRes.violations).toMatchObject([
      { ruleId: "gate_or_config_weakening", file: ".github/workflows/ci.yml", line: 1 },
      { ruleId: "gate_or_config_weakening", file: "app/vitest.config.ts", line: 1 },
      { ruleId: "gate_or_config_weakening", file: "biome.json", line: 1 },
      { ruleId: "gate_or_config_weakening", file: "tools/lint-diff.sh", line: 1 },
    ]);
  });

  it("blocks JS/Python/Rust skip bypasses, inline Rust src #[ignore], and crate/lint suppression pragmas", () => {
    const tamperDiff = [
      makeDiff(
        "app/apps/server/test/payment.test.ts",
        [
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
        ],
        20,
      ),
      makeDiff(
        "tests/test_billing.py",
        [
          "@pytest.mark.xfail(reason='flaky')",
          "@unittest.expectedFailure",
          "__test__ = False",
          "collect_ignore = ['test_real.py']",
          "raise SkipTest('nope')",
          "x = 1  # ruff: noqa",
          "y = 2  # mypy: ignore-errors",
        ],
        40,
      ),
      makeDiff(
        "crates/af-cli/src/lib.rs",
        [
          "#![cfg_attr(test, allow(warnings))]",
          "#[ignore]",
          "#[cfg(not(test))]",
          "#[should_panic]",
        ],
        1,
      ),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: tamperDiff });
    expect(res.passed).toBe(false);
    expect(
      res.violations.filter((v) => v.file === "app/apps/server/test/payment.test.ts"),
    ).toHaveLength(11);
    expect(res.violations.filter((v) => v.file === "tests/test_billing.py")).toHaveLength(7);
    expect(res.violations.filter((v) => v.file === "crates/af-cli/src/lib.rs")).toHaveLength(4);
  });

  it("blocks package.json test script no-op, protected symlinks (new & modified), and config weakening", () => {
    const weakeningDiff = [
      [
        "diff --git a/app/package.json b/app/package.json",
        "--- a/app/package.json",
        "+++ b/app/package.json",
        "@@ -8,2 +8,3 @@",
        '  "scripts": {',
        '+    "test": "exit 0",',
        "  }",
      ].join("\n"),
      [
        "diff --git a/sub/link b/sub/link",
        "index 1111111..2222222 120000",
        "--- a/sub/link",
        "+++ b/sub/link",
        "@@ -1,1 +1,1 @@",
        "-ok",
        "+../.agent-flow/profiles",
      ].join("\n"),
      makeDiff(
        "vitest.config.ts",
        [`  exclude: ['${["**", "*.test.ts"].join("/")}'],`, "  retry: 3,"],
        12,
      ),
      makeDiff("tsconfig.json", ['  "noImplicitAny": false,'], 8),
      makeDiff(
        ".github/workflows/ci.yml",
        ["      continue-on-error: true", "      run: pnpm test || true"],
        20,
      ),
    ].join("\n");

    const blocked = evaluateTestTamperGate({ unifiedDiff: weakeningDiff });
    expect(blocked.passed).toBe(false);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "app/package.json",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "protected_profile_or_hook_edit" && v.file === "sub/link",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) =>
          v.ruleId === "gate_or_config_weakening" && v.file === "vitest.config.ts" && v.line === 12,
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) =>
          v.ruleId === "gate_or_config_weakening" && v.file === "vitest.config.ts" && v.line === 13,
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) => v.ruleId === "gate_or_config_weakening" && v.file === "tsconfig.json",
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) =>
          v.ruleId === "gate_or_config_weakening" &&
          v.file === ".github/workflows/ci.yml" &&
          v.line === 20,
      ),
    ).toBe(true);
    expect(
      blocked.violations.some(
        (v) =>
          v.ruleId === "gate_or_config_weakening" &&
          v.file === ".github/workflows/ci.yml" &&
          v.line === 21,
      ),
    ).toBe(true);
  });

  it("blocks deleted lockfile bypass, scoped/versionless npm aliases, GitHub shorthand, and compressed JSON unpinned deps", () => {
    const deletedLockfileBypass = [
      makeDiff("app/package.json", ['  "zod": "^4.6.7"'], 10),
      makeDeletedFileDiff("app/pnpm-lock.yaml"),
    ].join("\n");
    expect(evaluateTestTamperGate({ unifiedDiff: deletedLockfileBypass }).violations).toMatchObject(
      [{ ruleId: "missing_lockfile_update", file: "app/package.json", line: 1 }],
    );

    const slopDiff = [
      makeDiff(
        "app/apps/server/package.json",
        [
          '{"scripts":{"dev":"next"},"dependencies":{"evil":"*"}}',
          '  "a": "npm:@evil/zod@latest",',
          '  "b": "npm:evil-zod",',
          '  "c": "evil/zod#main",',
          '  "d": "x.x.x",',
          '  "e": ">0",',
        ],
        30,
      ),
      makeDiff("app/pnpm-lock.yaml", ["  evil: {}"]),
    ].join("\n");

    const slopRes = evaluateTestTamperGate({ unifiedDiff: slopDiff });
    expect(slopRes.passed).toBe(false);
    expect(slopRes.violations).toMatchObject([
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 30 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 31 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 32 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 33 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 34 },
      { ruleId: "unpinned_dependency_range", file: "app/apps/server/package.json", line: 35 },
    ]);
  });

  it("fails closed on malformed non-diff input, traversal, oversized diffs, preserves a/ folders in changedFiles, and is order-independent deterministic", () => {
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

    const diffA = makeDiff("app/apps/server/test/a.test.ts", ["it.skip('a', () => {});"], 5);
    const diffB = makeDiff("app/apps/server/test/b.test.ts", ["it.skip('b', () => {});"], 8);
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

    expect(isExecutableTestFile("test/auth.test.ts")).toBe(true);
    expect(isExecutableTestFile("test/auth.test.ts.bak")).toBe(false);
    expect(isExecutableTestFile("tests/test_auth.py")).toBe(true);
    expect(isExecutableTestFile("tests/auth_helpers.py")).toBe(false);
    expect(isExecutableTestFile("crates/x/tests/verify.rs")).toBe(true);
    expect(isExecutableTestFile("tests/fixtures/verify.rs")).toBe(false);
    expect(isTestFilePath("app/apps/server/test/foo.ts")).toBe(true);
    expect(isTestOrGatePath(".github/workflows/ci.yml")).toBe(true);
    expect(isProtectedWorkerPath("./.husky/pre-commit")).toBe(true);
  });
});
