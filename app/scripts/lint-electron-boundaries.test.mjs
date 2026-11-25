import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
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
  it("allows clean layered imports across renderer, preload, and main and ignores shadowed parameter names", () => {
    const root = createTempTree({
      "apps/web/src/components/view.tsx": [
        'import type { CodedenDesktopApi } from "@codeden/contracts";',
        'import { Streamdown } from "streamdown";',
        'import guide from "../../../../docs/factory-loop.md?raw";',
        'import { helper } from "../lib/helper";',
        "export function View() { return <Streamdown>{helper() + guide}</Streamdown>; }",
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
        'import * as cp from "node:child_process";',
        'import { ipcMain } from "electron";',
        'import { CHANNELS } from "../shared/channels";',
        "export function helperWithShadowedParam(cp: { execSync: () => void }) {",
        "  cp.execSync();",
        "}",
        "export function wire() {",
        "  ipcMain.handle(CHANNELS.info, () => readFile('/tmp/x', 'utf8'));",
        "  return cp.spawn;",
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

  it("flags renderer imports of electron, all Node built-ins + original-fs, backend packages, query suffixes, and relative escapes", () => {
    const badRenderer = [
      'import { ipcRenderer } from "electron?raw";',
      'import fs from "node:fs";',
      'import origFs from "original-fs";',
      'import { performance } from "perf_hooks";',
      'import { AsyncLocalStorage } from "async_hooks";',
      'import { execFile } from "child_process";',
      'import { startServer } from "@codeden/server";',
      'import { runWorker } from "@codeden/runner/worker";',
      'import { prov } from "@codeden/providers";',
      'import { secret } from "../../../server/src/security";',
      'import { mainWin } from "../../../desktop/src/main/window";',
      'import { worktree } from "../../../runner/src/workspace/worktree";',
      'import { cliMain } from "../../../cli/src/index";',
      "export const used = [ipcRenderer, fs, origFs, performance, AsyncLocalStorage, execFile, startServer, runWorker, prov, secret, mainWin, worktree, cliMain];",
    ].join("\n");

    const violations = scanSourceForElectronBoundaries(
      badRenderer,
      "apps/web/src/components/bad.ts",
    );
    expect(
      violations.map((v) => ({ ruleId: v.ruleId, line: v.line, specifier: v.specifier })),
    ).toEqual([
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON, line: 1, specifier: "electron?raw" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 2, specifier: "node:fs" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 3,
        specifier: "original-fs",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 4,
        specifier: "perf_hooks",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 5,
        specifier: "async_hooks",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 6,
        specifier: "child_process",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 7,
        specifier: "@codeden/server",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 8,
        specifier: "@codeden/runner/worker",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 9,
        specifier: "@codeden/providers",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 10,
        specifier: "../../../server/src/security",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 11,
        specifier: "../../../desktop/src/main/window",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 12,
        specifier: "../../../runner/src/workspace/worktree",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER,
        line: 13,
        specifier: "../../../cli/src/index",
      },
    ]);
  });

  it("catches direct createRequire()() invocation, shadowed const folding, destructured getBuiltinModule, TS import types, and re-exports", () => {
    const sneakyRenderer = [
      'export { startServer } from "@codeden/server";',
      'export * from "node:os";',
      'import netMod = require("net");',
      'export type Win = import("electron").BrowserWindow;',
      'import { createRequire } from "node:module";',
      'const modName = "electron";',
      "export async function sneaky() {",
      "  const a = await import(modName);",
      '  const b = (0, require)("tls?raw");',
      "  const { getBuiltinModule } = process;",
      '  const c = getBuiltinModule("dgram");',
      '  const d = createRequire(import.meta.url)("electron");',
      "  function innerShadow() {",
      '    const modName = "safe-inner";',
      "    return modName;",
      "  }",
      "  return [netMod, a, b, c, d, innerShadow()];",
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
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON, line: 8, specifier: "electron" },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN, line: 9, specifier: "tls?raw" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        line: 11,
        specifier: "node:dgram",
      },
      { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON, line: 12, specifier: "electron" },
    ]);
  });

  it("enforces strict preload allowlist, main sync IO aliasing/original-fs/dynamic createRequire, and syntax parse-error fail-closed", () => {
    const badPreload = [
      'import { readFileSync } from "original-fs";',
      'import os from "os";',
      'import { execa } from "execa";',
      'import { prov } from "@codeden/providers";',
      'import { app } from "../../../web/src/App";',
      'import { startServer } from "../../../server/src/server";',
      "export const p = [readFileSync, os, execa, prov, app, startServer];",
    ].join("\n");

    const preloadViolations = scanSourceForElectronBoundaries(
      badPreload,
      "apps/desktop/src/preload/bad.ts",
    );
    expect(preloadViolations.map((v) => ({ ruleId: v.ruleId, specifier: v.specifier }))).toEqual([
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "original-fs" },
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_NODE_IO, specifier: "os" },
      { ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT, specifier: "execa" },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.PRELOAD_NO_APP_CROSS_IMPORT,
        specifier: "@codeden/providers",
      },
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
      'import * as fsMod from "node:fs";',
      'import * as origFs from "original-fs";',
      "export async function hotIpc() {",
      '  fsMod.default.readFileSync("/tmp/a", "utf8");',
      '  fsMod.writeFileSync.call(fsMod, "/tmp/b", "x");',
      '  origFs.readFileSync("/tmp/orig", "utf8");',
      "  const { readFileSync: rf = () => '' } = fsMod;",
      '  rf("/tmp/c");',
      '  const { createRequire } = await import("module");',
      "  const r = createRequire(import.meta.url);",
      '  r("fs").readFileSync("/tmp/d", "utf8");',
      "  let execRef;",
      '  execRef = r("child_process").execSync;',
      '  execRef("true");',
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
        specifier: "writeFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 9,
        specifier: "readFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 11,
        specifier: "readFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 14,
        specifier: "readFileSync",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
        line: 17,
        specifier: "execSync",
      },
    ]);

    const syntaxErr = scanSourceForElectronBoundaries(
      "import { from ;;;",
      "apps/web/src/broken.ts",
    );
    expect(syntaxErr).toHaveLength(1);
    expect(syntaxErr[0]?.ruleId).toBe(ELECTRON_BOUNDARY_RULES.PARSE_ERROR);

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

  it("supports --diff under nested app/ subdir for untracked + tracked edits, human/JSON output, --no-default-allowlist, and rejects unsafe refs", () => {
    const repo = createTempTree({
      "app/apps/desktop/src/main/window-state.ts": [
        'import { readFileSync } from "node:fs";',
        'export function loadState() { return readFileSync("/tmp/state", "utf8"); }',
      ].join("\n"),
      "app/apps/web/src/tracked.ts": "export const ok = true;\n",
    });
    const appDir = join(repo, "app");

    execFileSync("git", ["init"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["config", "user.email", "test@example.com"], {
      cwd: repo,
      stdio: "ignore",
    });
    execFileSync("git", ["config", "user.name", "Test"], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["add", "."], { cwd: repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-m", "baseline"], { cwd: repo, stdio: "ignore" });

    const cleanHuman = runCli(["--root", appDir, "--diff", "HEAD"]);
    expect(cleanHuman.status).toBe(0);
    expect(cleanHuman.stdout).toContain("lint-electron-boundaries: OK");

    const noAllowlistRes = runCli(["--root", appDir, "--no-default-allowlist"]);
    expect(noAllowlistRes.status).toBe(1);
    expect(noAllowlistRes.stderr).toContain("main-no-blocking-sync-io");
    expect(noAllowlistRes.stderr).toContain("Hint:");

    writeFileSync(
      join(appDir, "apps/web/src/tracked.ts"),
      'import fs from "node:fs";\nexport const bad = fs;\n',
      "utf8",
    );
    writeFileSync(
      join(appDir, "apps/web/src/untracked-new.ts"),
      'import { ipcRenderer } from "electron";\nexport const bad2 = ipcRenderer;\n',
      "utf8",
    );
    const diffRes = runCli(["--root", appDir, "--diff", "HEAD", "--json"]);
    expect(diffRes.status).toBe(1);
    const diffJson = JSON.parse(diffRes.stdout);
    expect(diffJson.ok).toBe(false);
    expect(diffJson.scannedFiles).toBe(2);
    expect(diffJson.violations.map((v) => ({ file: v.file, ruleId: v.ruleId }))).toEqual([
      { file: "apps/web/src/tracked.ts", ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN },
      {
        file: "apps/web/src/untracked-new.ts",
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON,
      },
    ]);

    const symlinkAppDir = join(repo, "app-link");
    symlinkSync(appDir, symlinkAppDir);
    const symlinkDiffRes = runCli(["--root", symlinkAppDir, "--diff", "HEAD", "--json"]);
    expect(symlinkDiffRes.status).toBe(1);
    const symlinkDiffJson = JSON.parse(symlinkDiffRes.stdout);
    expect(symlinkDiffJson.ok).toBe(false);
    expect(symlinkDiffJson.scannedFiles).toBe(2);
    expect(symlinkDiffJson.violations.map((v) => ({ file: v.file, ruleId: v.ruleId }))).toEqual([
      { file: "apps/web/src/tracked.ts", ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN },
      {
        file: "apps/web/src/untracked-new.ts",
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON,
      },
    ]);

    expect(() => scanElectronBoundaries({ rootDir: appDir, diffBase: "--output=pwn" })).toThrow(
      /Invalid --diff base ref/,
    );
    const cliBadRef = runCli(["--root", appDir, "--diff", "--exec=evil"]);
    expect(cliBadRef.status).toBe(2);
    expect(cliBadRef.stderr).toContain("Invalid --diff base ref");
  });

  it("audits the real repo: 0 import boundary violations across web/preload/main and zero unexpected sync IO outside window.ts", () => {
    const report = scanElectronBoundaries({ rootDir: APP_ROOT });
    expect(report.scannedFiles).toBeGreaterThan(50);

    const importViolations = report.violations.filter(
      (v) => v.ruleId !== ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO,
    );
    expect(importViolations).toEqual([]);

    const unexpectedSyncViolations = report.violations.filter(
      (v) =>
        v.ruleId === ELECTRON_BOUNDARY_RULES.MAIN_NO_BLOCKING_SYNC_IO &&
        v.file !== "apps/desktop/src/main/window.ts",
    );
    expect(unexpectedSyncViolations).toEqual([]);
  });
});
