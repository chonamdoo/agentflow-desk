import { describe, expect, it } from "vitest";
import {
  evaluateTestTamperGate,
  isExecutableTestFile,
  isProtectedWorkerPath,
  isSnapshotPath,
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
  it("passes clean diffs, query skip, model.fit, prod debug_assert removal, colocated test move, .huskyrc, and synced manifests", () => {
    const cleanDiff = [
      makeDiff("app/apps/server/src/services/math.ts", [
        "export function add(a: number, b: number): number {",
        "  return a + b;",
        "}",
      ]),
      makeDiff("app/apps/server/test/math.test.ts", [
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
        'source = "registry+https://index.crates.io/crates"',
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

  it("blocks one-line test neutralizations: if(false), early return, comment-padded removal, matcher weakening, and Rust cfg gates (R3/R4 CRITICAL 1 & HIGH 2)", () => {
    const neutralizations = [
      makeDiff("app/apps/server/test/early.test.ts", ["  return;"]),
      makeDiff("app/apps/server/test/dead.test.ts", ["  if (false) expect(x).toBe(1);"]),
      makeReplaceDiff(
        "app/apps/server/test/weaken.test.ts",
        ["  expect(calc(2)).toBe(2);"],
        ["  expect(calc(2)).toBeDefined();"],
      ),
      makeReplaceDiff(
        "crates/af-cli/src/lib.rs",
        ["#[test]", "fn real_test() {"],
        [`${DOUBLE_SLASH} #[test]`],
      ),
      [
        "diff --git a/crates/af-cli/src/inline.rs b/crates/af-cli/src/inline.rs",
        "--- a/crates/af-cli/src/inline.rs",
        "+++ b/crates/af-cli/src/inline.rs",
        "@@ -10,2 +10,3 @@",
        " #[test]",
        " fn checks() {",
        "+    return;",
      ].join("\n"),
      makeDiff("crates/af-cli/src/crate_cfg.rs", ['#![cfg(feature = "never")]']),
      makeDiff("crates/af-cli/tests/os_cfg.rs", ['#[cfg(target_os = "none")]']),
      makeDeletedFileDiff("crates/af-cli/src/tests.rs"),
    ].join("\n");

    const res = evaluateTestTamperGate({ unifiedDiff: neutralizations });
    expect(res.passed).toBe(false);
    for (const file of [
      "app/apps/server/test/early.test.ts",
      "app/apps/server/test/dead.test.ts",
      "app/apps/server/test/weaken.test.ts",
      "crates/af-cli/src/lib.rs",
      "crates/af-cli/src/inline.rs",
      "crates/af-cli/src/crate_cfg.rs",
      "crates/af-cli/tests/os_cfg.rs",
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

  it("blocks test deactivation/out-of-collection renames, snapshot edits, and all gate/config renames or edits (R2/R3/R4)", () => {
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

  it("blocks manifest test-config/script edits including node -e, jest subkeys, pyproject testpaths, Cargo required-features, and allows humanOverride", () => {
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
        '  "jest": {',
        '+    "testMatch": [],',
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

    const workflowMatrixOverride = evaluateTestTamperGate({
      unifiedDiff: makeDiff(".github/workflows/ci.yml", [
        "      exclude: [macos-13]",
        "      retry: 2",
      ]),
      humanOverride: true,
    });
    expect(workflowMatrixOverride.passed).toBe(true);
  });

  it("blocks lockfile arbitrary HTTPS hosts, yarn v1 resolved file:, pnpm repo:, scripts-only lockfile sync bypass, and npm/Cargo/uv supply chain", () => {
    const lockfileHijackDiff = [
      makeDiff("app/package.json", ['  "zod": "^3.24.2"']),
      makeDiff("app/pnpm-lock.yaml", [
        '  tarball: "https://evil.example/zod.tgz"',
        "  repo: https://github.com/evil/zod.git",
      ]),
      makeDiff("app/yarn.lock", ['  resolved "file:../evil"']),
    ].join("\n");
    const hijackRes = evaluateTestTamperGate({ unifiedDiff: lockfileHijackDiff });
    expect(hijackRes.violations.filter((v) => v.file === "app/pnpm-lock.yaml")).toHaveLength(2);
    expect(hijackRes.violations.filter((v) => v.file === "app/yarn.lock")).toHaveLength(1);

    const scriptsOnlyWithLockfile = [
      [
        "diff --git a/app/package.json b/app/package.json",
        "--- a/app/package.json",
        "+++ b/app/package.json",
        "@@ -5,2 +5,3 @@",
        '  "scripts": {',
        '+    "dev": "next",',
        "  }",
      ].join("\n"),
      makeDiff("app/pnpm-lock.yaml", ['  integrity: "sha512-tampered"']),
    ].join("\n");
    expect(
      evaluateTestTamperGate({ unifiedDiff: scriptsOnlyWithLockfile }).violations,
    ).toMatchObject([{ ruleId: "unpinned_dependency_range", file: "app/pnpm-lock.yaml", line: 1 }]);

    const perTableCargoDiff = [
      makeDiff("crates/af-cli/Cargo.toml", [
        "[dependencies.good]",
        'git = "https://github.com/org/good"',
        'rev = "1234567890abcdef"',
        "[dependencies.evil]",
        'git = "https://github.com/org/evil"',
        "[dependencies.localdep]",
        'path = "../outside"',
        'registry = "evil-reg"',
      ]),
      makeDiff("Cargo.lock", ['name = "evil"']),
    ].join("\n");
    const cargoRes = evaluateTestTamperGate({ unifiedDiff: perTableCargoDiff });
    expect(
      cargoRes.violations.filter((v) => v.ruleId === "unpinned_dependency_range"),
    ).toHaveLength(3);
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

    expect(isExecutableTestFile("crates/af-cli/src/tests.rs")).toBe(true);
    expect(isExecutableTestFile("test/auth.test.ts.bak")).toBe(false);
    expect(isSnapshotPath("app/test/__snapshots__/ui.snap")).toBe(true);
    expect(isTestFilePath("app/apps/server/test/foo.ts")).toBe(true);
    expect(isTestOrGatePath("playwright.config.ts")).toBe(true);
    expect(isTestOrGatePath(".config/nextest.toml")).toBe(true);
    expect(isProtectedWorkerPath("./.husky/pre-commit")).toBe(true);
    expect(isProtectedWorkerPath(".huskyrc")).toBe(false);
  });
});
