import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
  DEFAULT_MAIN_SYNC_IO_ALLOWLIST,
  ELECTRON_BOUNDARY_RULES,
  scanElectronBoundaries,
  scanSourceForElectronBoundaries,
} from "./lint-electron-boundaries.mjs";

const APP_ROOT = fileURLToPath(new URL("..", import.meta.url));
const SCRIPT_PATH = fileURLToPath(new URL("./lint-electron-boundaries.mjs", import.meta.url));
const tempDirs = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createTempTree(files) {
  const root = mkdtempSync(join(tmpdir(), "electron-boundaries-test-"));
  tempDirs.push(root);
  for (const [rel, content] of Object.entries(files)) {
    const full = join(root, rel);
    mkdirSync(dirname(full), { recursive: true });
    writeFileSync(full, content, "utf8");
  }
  return root;
}

function runCli(args) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], {
    cwd: APP_ROOT,
    encoding: "utf8",
  });
}

describe("lint-electron-boundaries static AST analyzer", () => {
  it("allows clean layered imports across renderer, preload, and main", () => {
    const root = createTempTree({
      "apps/web/src/components/view.tsx": [
        'import type { CodedenDesktopApi } from "@codeden/contracts";',
        'import { Streamdown } from "streamdown";',
        'import { helper } from "../lib/helper";',
        "export function View() { return <Streamdown>{helper()}</Streamdown>; }",
      ].join("\n"),
      "apps/web/src/lib/helper.ts": 'export function helper() { return "ok"; }\n',
      "apps/desktop/src/preload/preload.ts": [
        'import type { CodedenDesktopApi } from "@codeden/contracts";',
        'import { contextBridge, ipcRenderer } from "electron";',
        'import { CHANNELS } from "../shared/channels";',
        'contextBridge.exposeInMainWorld("api", { info: () => ipcRenderer.invoke(CHANNELS.info) });',
      ].join("\n"),
      "apps/desktop/src/main/ipc.ts": [
        'import { readFile } from "node:fs/promises";',
        'import { ipcMain } from "electron";',
        'import { CHANNELS } from "../shared/channels";',
        "export function wire() {",
        "  ipcMain.handle(CHANNELS.info, () => readFile('/tmp/x', 'utf8'));",
        "}",
      ].join("\n"),
      "apps/desktop/src/main/first-run.ts": [
        'import { readFileSync } from "node:fs";',
        'export function loadInit() { return readFileSync("/tmp/init", "utf8"); }',
      ].join("\n"),
    });

    const report = scanElectronBoundaries({ rootDir: root });
    expect(report.ok).toBe(true);
    expect(report.scannedFiles).toBe(5);
    expect(report.violations).toEqual([]);
  });

  it("flags renderer imports of electron, node built-ins, @codeden/server, @codeden/runner, and relative escapes", () => {
    const badRenderer = [
      'import { ipcRenderer } from "electron";',
      'import fs from "node:fs";',
      'import path from "path";',
      'import { execFile } from "child_process";',
      'import { createHash } from "crypto";',
      'import { startServer } from "@codeden/server";',
      'import { runWorker } from "@codeden/runner/worker";',
      'import { secret } from "../../../server/src/security";',
      'import { mainWin } from "../../../desktop/src/main/window";',
      'import { worktree } from "../../../runner/src/workspace/worktree";',
      "export const used = [ipcRenderer, fs, path, execFile, createHash, startServer, runWorker, secret, mainWin, worktree];",
    ].join("\n");

    const violations = scanSourceForElectronBoundaries(
      badRenderer,
      "apps/web/src/components/bad.ts",
    );
    expect(
      violations.map((v) => ({ ruleId: v.ruleId, line: v.line, specifier: v.specifier })),
    ).toEqual([
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON, line: 1, specifier: "electron" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 2, specifier: "node:fs" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 3, specifier: "path" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 4,
        specifier: "child_process",
      },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 5, specifier: "crypto" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 6,
        specifier: "@codeden/server",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 7,
        specifier: "@codeden/runner/worker",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 8,
        specifier: "../../../server/src/security",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 9,
        specifier: "../../../desktop/src/main/window",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 10,
        specifier: "../../../runner/src/workspace/worktree",
      },
    ]);
  });

  it("catches dynamic import(), require(), createRequire(), TS import-equals, TS import types, re-exports, and const-folded specifiers", () => {
    const sneakyRenderer = [
      'export { startServer } from "@codeden/server";',
      'export * from "node:os";',
      'import netMod = require("net");',
      'export type Win = import("electron").BrowserWindow;',
      'import { createRequire } from "node:module";',
      'const modName = "node:" + "http";',
      "export async function sneaky() {",
      "  const a = await import(modName);",
      '  const b = (0, require)("tls");',
      '  const c = process.getBuiltinModule("dgram");',
      "  const localReq = createRequire(import.meta.url);",
      '  const d = localReq("zlib");',
      "  return [netMod, a, b, c, d];",
      "}",
    ].join("\n");

    const violations = scanSourceForElectronBoundaries(sneakyRenderer, "apps/web/src/sneaky.ts");
    expect(
      violations.map((v) => ({ ruleId: v.ruleId, line: v.line, specifier: v.specifier })),
    ).toEqual([
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 1,
        specifier: "@codeden/server",
      },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 2, specifier: "node:os" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 3, specifier: "net" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON, line: 4, specifier: "electron" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 5,
        specifier: "node:module",
      },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 8, specifier: "node:http" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 9, specifier: "tls" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 10,
        specifier: "node:dgram",
      },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 12, specifier: "zlib" },
    ]);
  });

  it("enforces preload isolation and main-process renderer-import + blocking sync I/O guards", () => {
    const badPreload = [
      'import { readFileSync } from "node:fs";',
      'import { spawn } from "child_process";',
      'import { request } from "http";',
      'import { createConnection } from "net";',
      'import { app } from "../../../web/src/App";',
      'import { startServer } from "../../../server/src/server";',
      "export const p = [readFileSync, spawn, request, createConnection, app, startServer];",
    ].join("\n");

    const preloadViolations = scanSourceForElectronBoundaries(
      badPreload,
      "apps/desktop/src/preload/bad.ts",
    );
    expect(preloadViolations.map((v) => ({ ruleId: v.ruleId, specifier: v.specifier }))).toEqual([
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "node:fs" },
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "child_process" },
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "http" },
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "net" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT,
        specifier: "../../../web/src/App",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT,
        specifier: "../../../server/src/server",
      },
    ]);

    const badMain = [
      'import React from "react";',
      'import { createRoot } from "react-dom/client";',
      'import { Shell } from "../../../web/src/Shell";',
      'import { readFileSync as readSync } from "node:fs";',
      'import * as cp from "node:child_process";',
      "export async function hotIpc() {",
      '  const data = readSync("/tmp/a", "utf8");',
      '  cp.execFileSync("/bin/echo", ["hi"]);',
      '  const { writeFileSync } = await import("node:fs");',
      '  writeFileSync("/tmp/b", data);',
      "  const spawnFn = cp.spawnSync;",
      '  spawnFn("/bin/true");',
      "  return [React, createRoot, Shell];",
      "}",
    ].join("\n");

    const mainViolations = scanSourceForElectronBoundaries(
      badMain,
      "apps/desktop/src/main/ipc-hot.ts",
    );
    expect(
      mainViolations.map((v) => ({ ruleId: v.ruleId, line: v.line, specifier: v.specifier })),
    ).toEqual([
      { ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT, line: 1, specifier: "react" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT,
        line: 2,
        specifier: "react-dom/client",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_RENDERER_IMPORT,
        line: 3,
        specifier: "../../../web/src/Shell",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 7,
        specifier: "readFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 8,
        specifier: "execFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 10,
        specifier: "writeFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 12,
        specifier: "spawnSync",
      },
    ]);

    const allowlistedCheck = scanSourceForElectronBoundaries(
      'import { readFileSync } from "node:fs";\nexport const x = readFileSync("/tmp/a", "utf8");\n',
      "apps/desktop/src/main/window-state.ts",
      { mainSyncIoAllowlist: DEFAULT_MAIN_SYNC_IO_ALLOWLIST },
    );
    expect(allowlistedCheck).toEqual([]);

    const disabledAllowlistCheck = scanSourceForElectronBoundaries(
      'import { readFileSync } from "node:fs";\nexport const x = readFileSync("/tmp/a", "utf8");\n',
      "apps/desktop/src/main/window-state.ts",
      { mainSyncIoAllowlist: new Set() },
    );
    expect(disabledAllowlistCheck).toHaveLength(1);
    expect(disabledAllowlistCheck[0]?.ruleId).toBe(
      ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
    );
  });

  it("supports --diff incremental mode, JSON output, deterministic non-zero exit codes, and rejects unsafe git refs", () => {
    const repo = createTempTree({
      "apps/desktop/src/main/legacy-hot.ts": [
        'import { writeFileSync } from "node:fs";',
        'export function legacy() { writeFileSync("/tmp/legacy", "1"); }',
      ].join("\n"),
      "apps/web/src/clean.ts": "export const ok = true;\n",
    });

    execFileSync("git", ["init"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["config", "user.email", "test@example.com"], {
      cwd: repo,
      stdio: "ignore",
    });
    execFileSync("git", ["config", "user.name", "Test"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["add", "."], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-m", "baseline"], { cwd: repo, stdio: "ignore" });

    const cleanDiffRes = runCli(["--root", repo, "--diff", "HEAD", "--json"]);
    expect(cleanDiffRes.status).toBe(0);
    const cleanJson = JSON.parse(cleanDiffRes.stdout);
    expect(cleanJson.ok).toBe(true);
    expect(cleanJson.mode).toBe("diff");
    expect(cleanJson.scannedFiles).toBe(0);

    writeFileSync(
      join(repo, "apps/web/src/new-bad.ts"),
      'import { ipcRenderer } from "electron";\nexport const bad = ipcRenderer;\n',
      "utf8",
    );
    const failDiffRes = runCli(["--root", repo, "--diff", "HEAD", "--json"]);
    expect(failDiffRes.status).toBe(1);
    const failJson = JSON.parse(failDiffRes.stdout);
    expect(failJson.ok).toBe(false);
    expect(failJson.scannedFiles).toBe(1);
    expect(failJson.violations).toHaveLength(1);
    expect(failJson.violations[0]?.ruleId).toBe(ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON);

    const badRefRes = runCli(["--root", repo, "--diff", "--exec=evil"]);
    expect(badRefRes.status).toBe(1);
  });

  it("audits the real repo: 0 import boundary violations across web/preload/main and catches interactive sync IO in window.ts", () => {
    const report = scanElectronBoundaries({ rootDir: APP_ROOT });
    expect(report.scannedFiles).toBeGreaterThan(50);

    const importViolations = report.violations.filter(
      (v) => v.ruleId !== ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
    );
    expect(importViolations).toEqual([]);

    const syncViolations = report.violations.filter(
      (v) => v.ruleId === ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
    );
    expect(syncViolations.map((v) => ({ file: v.file, specifier: v.specifier }))).toEqual([
      { file: "apps/desktop/src/main/window.ts", specifier: "writeFileSync" },
    ]);
  });
});
