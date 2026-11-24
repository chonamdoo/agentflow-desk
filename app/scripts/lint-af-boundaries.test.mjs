import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  scanAfBoundaries,
  scanDiffLowValueComments,
  scanDirectAfLedgerWrites,
  scanLowValueComments,
  scanTestHygieneAst,
} from "./lint-af-boundaries.mjs";

const tempDirs = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createTempTree(files) {
  const root = mkdtempSync(join(tmpdir(), "af-boundaries-test-"));
  tempDirs.push(root);
  for (const [rel, content] of Object.entries(files)) {
    const full = join(root, rel);
    mkdirSync(join(full, ".."), { recursive: true });
    writeFileSync(full, content, "utf8");
  }
  return root;
}

describe("lint-af-boundaries AST and boundary guards", () => {
  it("flags direct af/afx process spawns and role input sends outside allowlisted files", () => {
    const root = createTempTree({
      "apps/server/src/bad-spawn.ts": [
        'import { spawn } from "node:child_process";',
        'export function run() { return spawn("af", ["status"]); }',
      ].join("\n"),
      "apps/server/src/bad-wake.ts": [
        "export function nudge(svc: { sendRoleInput: (id: string) => void }) {",
        '  svc.sendRoleInput("s1");',
        "}",
      ].join("\n"),
      "apps/server/src/af/invoke.ts": [
        'import { spawn } from "node:child_process";',
        'export function run() { return spawn("af", ["status"]); }',
      ].join("\n"),
      "apps/server/src/af/wake.ts": [
        "export function nudge(svc: { sendRoleInput: (id: string) => void }) {",
        '  svc.sendRoleInput("s1");',
        "}",
      ].join("\n"),
    });

    const violations = scanAfBoundaries(root);
    expect(violations).toEqual([
      {
        rule: "no-af-outside-invoker",
        file: "apps/server/src/bad-spawn.ts",
        line: 2,
        call: "spawn",
      },
      {
        rule: "no-role-input-outside-wake",
        file: "apps/server/src/bad-wake.ts",
        line: 2,
        call: "sendRoleInput",
      },
    ]);
  });

  it("AST guard: flags direct fs writes to .agent-flow ledger/control/intent/lock files while allowing reads", () => {
    const badSource = [
      'import { appendFileSync, readFileSync, writeFileSync, openSync } from "node:fs";',
      'import * as fs from "node:fs/promises";',
      'import { join } from "node:path";',
      'const ledgerPath = join(root, ".agent-flow", "runs", "r1", "ledger.jsonl");',
      "export async function mutate(root: string) {",
      '  const text = readFileSync(ledgerPath, "utf8");',
      '  const fd = openSync(ledgerPath, "r");',
      '  appendFileSync(ledgerPath, "{}\\n");',
      '  writeFileSync(join(root, ".agent-flow", "abort.intent"), "1");',
      '  writeFileSync(join(root, ".git", "agent-flow", "kit", "kit.json"), "{}");',
      '  await fs.rm(join(root, ".agent-flow", "tools.lock.json"));',
      '  openSync(join(root, "control.jsonl"), "a");',
      "  return [text, fd];",
      "}",
    ].join("\n");

    expect(scanDirectAfLedgerWrites(badSource, "apps/server/src/bad-ledger.ts")).toEqual([
      {
        rule: "no-direct-af-ledger-write",
        file: "apps/server/src/bad-ledger.ts",
        line: 8,
        call: "appendFileSync",
      },
      {
        rule: "no-direct-af-ledger-write",
        file: "apps/server/src/bad-ledger.ts",
        line: 9,
        call: "writeFileSync",
      },
      {
        rule: "no-direct-af-ledger-write",
        file: "apps/server/src/bad-ledger.ts",
        line: 10,
        call: "writeFileSync",
      },
      {
        rule: "no-direct-af-ledger-write",
        file: "apps/server/src/bad-ledger.ts",
        line: 11,
        call: "fs.rm",
      },
      {
        rule: "no-direct-af-ledger-write",
        file: "apps/server/src/bad-ledger.ts",
        line: 12,
        call: "openSync",
      },
    ]);

    const cleanSource = [
      'import { writeFileSync } from "node:fs";',
      'import { join } from "node:path";',
      "export function saveNote(dir: string) {",
      '  writeFileSync(join(dir, "notes.txt"), "hello");',
      "}",
    ].join("\n");
    expect(scanDirectAfLedgerWrites(cleanSource, "apps/server/src/clean.ts")).toEqual([]);
  });

  it("AST guard: flags focused and unreasoned skipped/todo tests while allowing reasoned Playwright skip and string literals", () => {
    const source = [
      'import { describe, it, test } from "vitest";',
      'describe.only("focused", () => {',
      '  it.only("one", () => {});',
      '  fit("two", () => {});',
      '  it.skip("three", () => {});',
      '  test.todo("four");',
      '  it.skipIf(true)("five", () => {});',
      '  it.skipIf(process.platform === "win32")("conditional platform guard", () => {});',
      '  test.skip(process.platform === "win32");',
      '  test.skip(process.platform === "win32", "");',
      '  test.skip(process.platform === "win32", "POSIX-only symlink behavior");',
      '  it("ignores string literals", (ctx) => {',
      "    const sample = \"it.only('x', () => {}) test.skip('y')\";",
      "    if (sample.length === 0) ctx.skip();",
      "  });",
      "});",
    ].join("\n");

    expect(scanTestHygieneAst(source, "apps/server/test/sample.test.ts")).toEqual([
      {
        rule: "no-focused-test",
        file: "apps/server/test/sample.test.ts",
        line: 2,
        call: "describe.only",
      },
      {
        rule: "no-focused-test",
        file: "apps/server/test/sample.test.ts",
        line: 3,
        call: "it.only",
      },
      {
        rule: "no-focused-test",
        file: "apps/server/test/sample.test.ts",
        line: 4,
        call: "fit",
      },
      {
        rule: "no-unreasoned-test-skip",
        file: "apps/server/test/sample.test.ts",
        line: 5,
        call: "it.skip",
      },
      {
        rule: "no-unreasoned-test-skip",
        file: "apps/server/test/sample.test.ts",
        line: 6,
        call: "test.todo",
      },
      {
        rule: "no-unreasoned-test-skip",
        file: "apps/server/test/sample.test.ts",
        line: 7,
        call: "it.skipIf",
      },
      {
        rule: "no-unreasoned-test-skip",
        file: "apps/server/test/sample.test.ts",
        line: 9,
        call: "test.skip",
      },
      {
        rule: "no-unreasoned-test-skip",
        file: "apps/server/test/sample.test.ts",
        line: 10,
        call: "test.skip",
      },
    ]);
  });

  it("ADR-0001 guard: flags low-value comments while preserving JSDoc, URLs in strings, license headers, and justified suppressions", () => {
    const source = [
      "/** Public API contract documented via JSDoc. */",
      'export const url = "https://example.com//not-a-comment";',
      "// SPDX-License-Identifier: MIT",
      "// biome-ignore lint/suspicious/noControlCharactersInRegex: strips ANSI escape codes",
      "// ---- helpers ----",
      "// TODO clean this up later",
      "// TODO(#123): tracked by issue",
      "// do not remove this call",
      "// increment counter",
      "// const oldValue = compute();",
      "// @ts-ignore",
      "// biome-ignore lint/style/noNonNullAssertion",
      "export const ok = 1;",
    ].join("\n");

    expect(scanLowValueComments(source, "apps/server/src/af/sample.ts")).toEqual([
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 5,
        call: "section-banner",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 6,
        call: "unlinked-todo",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 8,
        call: "constraint-excuse",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 9,
        call: "narrating-comment",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 10,
        call: "commented-out-code",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 11,
        call: "unsafe-ts-suppression",
      },
      {
        rule: "no-low-value-comments",
        file: "apps/server/src/af/sample.ts",
        line: 12,
        call: "unjustified-lint-suppression",
      },
    ]);
  });

  it("ADR-0001 diff guard: resolves repo top-level when invoked from app/ subdirectory", () => {
    const repo = createTempTree({
      "app/apps/server/src/af/mod.ts": "export const initial = 1;\n",
    });
    execFileSync("git", ["init", "-b", "main"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["config", "user.email", "test@afdesk.local"], {
      cwd: repo,
      stdio: "ignore",
    });
    execFileSync("git", ["config", "user.name", "Test"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["add", "."], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-m", "init"], { cwd: repo, stdio: "ignore" });

    writeFileSync(
      join(repo, "app/apps/server/src/af/mod.ts"),
      ["export const initial = 1;", "// TODO fix this later", "export const next = 2;"].join("\n"),
      "utf8",
    );

    expect(scanDiffLowValueComments(join(repo, "app"), "HEAD")).toEqual([
      {
        rule: "no-low-value-comments",
        file: "app/apps/server/src/af/mod.ts",
        line: 2,
        call: "unlinked-todo",
      },
    ]);
  });
});
