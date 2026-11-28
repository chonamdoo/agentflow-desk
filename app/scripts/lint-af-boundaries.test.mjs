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
import { scanSourceForSingleCore } from "./lint-single-core.mjs";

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

  it("AST guard: allows .agent-flow/compositions writes only in af/compositions.ts while blocking ledgers and other files", () => {
    const validCompositionsSource = [
      'import { mkdir, rename, unlink, writeFile } from "node:fs/promises";',
      'import { join } from "node:path";',
      "export async function save(root: string, id: string, yaml: string) {",
      '  const dir = join(root, ".agent-flow", "compositions");',
      "  await mkdir(dir, { recursive: true });",
      '  const tmp = join(dir, `.${id}.tmp`);',
      '  const dst = join(dir, `${id}.yaml`);',
      '  await writeFile(tmp, yaml, "utf8");',
      "  await rename(tmp, dst);",
      "  await unlink(dst);",
      "}",
    ].join("\n");

    expect(
      scanDirectAfLedgerWrites(validCompositionsSource, "apps/server/src/af/compositions.ts"),
    ).toEqual([]);
    expect(
      scanSourceForSingleCore(validCompositionsSource, "apps/server/src/af/compositions.ts"),
    ).toEqual([]);

    const otherFileBoundaryHits = scanDirectAfLedgerWrites(
      validCompositionsSource,
      "apps/server/src/af/other.ts",
    );
    expect(otherFileBoundaryHits.length).toBeGreaterThanOrEqual(3);
    expect(otherFileBoundaryHits.every((v) => v.rule === "no-direct-af-ledger-write")).toBe(true);

    const otherFileSingleCoreHits = scanSourceForSingleCore(
      validCompositionsSource,
      "apps/server/src/af/other.ts",
    );
    expect(otherFileSingleCoreHits.length).toBeGreaterThanOrEqual(4);
    expect(otherFileSingleCoreHits.every((v) => v.rule === "no-agent-flow-write")).toBe(true);

    const ledgerWriteInCompositions = [
      'import { writeFile } from "node:fs/promises";',
      'import { join } from "node:path";',
      "export async function bad(root: string) {",
      '  await writeFile(join(root, ".agent-flow", "runs", "r1", "ledger.jsonl"), "x");',
      '  await writeFile(join(root, ".agent-flow", "compositions", "ledger.jsonl"), "x");',
      '  await writeFile(join(root, ".agent-flow", "abort.intent"), "x");',
      '  await writeFile(join(root, ".agent-flow", "other.yaml"), "x");',
      "}",
    ].join("\n");

    const ledgerBoundaryHits = scanDirectAfLedgerWrites(
      ledgerWriteInCompositions,
      "apps/server/src/af/compositions.ts",
    );
    expect(ledgerBoundaryHits).toHaveLength(4);
    expect(ledgerBoundaryHits.every((v) => v.rule === "no-direct-af-ledger-write")).toBe(true);

    const ledgerSingleCoreHits = scanSourceForSingleCore(
      ledgerWriteInCompositions,
      "apps/server/src/af/compositions.ts",
    );
    expect(ledgerSingleCoreHits).toHaveLength(4);
    expect(ledgerSingleCoreHits.every((v) => v.rule === "no-agent-flow-write")).toBe(true);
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

  it("QA boundary guard: flags af invoker, control-bridge, and mutator imports from qa and qa-evidence", () => {
    const root = createTempTree({
      "apps/server/src/qa/x.ts": [
        'import { createAfInvoker } from "../af/invoke";',
        'import { createAfControlBridge } from "../af/control-bridge";',
        "export const refs = [createAfInvoker, createAfControlBridge];",
      ].join("\n"),
      "apps/server/src/qa/nested/runner.ts": [
        'import type { AfInvoker } from "../../af/invoke.ts";',
        "export async function load() {",
        '  const routes = await import("../../af/routes-table");',
        '  const pm = require("../../af/pm-af");',
        "  return [routes, pm];",
        "}",
        "export type Inv = AfInvoker;",
      ].join("\n"),
      "apps/server/src/qa-evidence/y.ts": [
        'import { af } from "../af/invoke";',
        'export { createAfControlBridge } from "../af/control-bridge.js";',
        "export const fn = af;",
      ].join("\n"),
    });

    const violations = scanAfBoundaries(root).sort(
      (a, b) => a.file.localeCompare(b.file) || a.line - b.line,
    );
    expect(violations).toEqual([
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa-evidence/y.ts",
        line: 1,
        call: "../af/invoke",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa-evidence/y.ts",
        line: 2,
        call: "../af/control-bridge.js",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa/nested/runner.ts",
        line: 1,
        call: "../../af/invoke.ts",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa/nested/runner.ts",
        line: 3,
        call: "../../af/routes-table",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa/nested/runner.ts",
        line: 4,
        call: "../../af/pm-af",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa/x.ts",
        line: 1,
        call: "../af/invoke",
      },
      {
        rule: "no-af-import-from-qa",
        file: "apps/server/src/qa/x.ts",
        line: 2,
        call: "../af/control-bridge",
      },
    ]);
  });

  it("QA boundary guard: allows projection and type-only projection imports from qa and qa-evidence, and leaves non-qa files unaffected", () => {
    const root = createTempTree({
      "apps/server/src/qa/read-only.ts": [
        'import type { AfBoardPrRow, AfBoardRunRow } from "../af/projection-types";',
        'import { ProjectionDb } from "../af/projection-db";',
        'import { projectionSnapshot } from "../af/projection-snapshot";',
        'import type { QaEvidenceSubmitRequest } from "@codeden/contracts";',
        'export const docNote = "../af/invoke";',
        "export type Row = AfBoardPrRow | AfBoardRunRow | QaEvidenceSubmitRequest;",
        "export const readers = [ProjectionDb, projectionSnapshot];",
      ].join("\n"),
      "apps/server/src/qa-evidence/clean.ts": [
        'import type { AfBoardAllSnapshot } from "../af/projection-types.ts";',
        'import { readRunFromDb } from "../af/projection-store";',
        'import { QaEvidenceCollector } from "./store";',
        "export type Snap = AfBoardAllSnapshot;",
        "export const refs = [readRunFromDb, QaEvidenceCollector];",
      ].join("\n"),
      "apps/server/src/server.ts": [
        'import { createAfControlBridge } from "./af/control-bridge";',
        'import { createAfInvoker } from "./af/invoke";',
        "export const wired = [createAfInvoker, createAfControlBridge];",
      ].join("\n"),
    });

    expect(scanAfBoundaries(root)).toEqual([]);
  });
});
