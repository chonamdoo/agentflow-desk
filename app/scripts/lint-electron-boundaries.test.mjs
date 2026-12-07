import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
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
  it("allows clean browser renderer imports and skips legacy desktop/preload/main paths", () => {
    const root = createTempTree({
      "apps/web/src/components/view.tsx": [
        'import type { CodedenDesktopApi } from "@codeden/contracts";',
        'import { Streamdown } from "streamdown";',
        'import guide from "../../../../docs/factory-loop.md?raw";',
        'import { helper } from "../lib/helper";',
        "export function View() { return <Streamdown>{helper() + guide}</Streamdown>; }",
      ].join("\n"),
      "apps/web/src/lib/helper.ts": 'export function helper() { return "ok"; }\n',
      "apps/desktop/src/main/legacy.ts":
        'import { readFileSync } from "node:fs";\nexport { readFileSync };\n',
    });

    const report = scanElectronBoundaries({ rootDir: root });
    expect(report.ok).toBe(true);
    expect(report.scannedFiles).toBe(2);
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

  it("fails closed on renderer syntax parse errors", () => {
    const syntaxErr = scanSourceForElectronBoundaries(
      "import { from ;;;",
      "apps/web/src/broken.ts",
    );
    expect(syntaxErr).toHaveLength(1);
    expect(syntaxErr[0]?.ruleId).toBe(ELECTRON_BOUNDARY_RULES.PARSE_ERROR);
  });

  it("supports --diff under nested app/ subdir for untracked + tracked edits, human/JSON output, and rejects unsafe refs", () => {
    const repo = createTempTree({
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

  it("audits the real repo: 0 boundary violations across apps/web/src when apps/desktop is absent", () => {
    const report = scanElectronBoundaries({ rootDir: APP_ROOT });
    expect(report.ok).toBe(true);
    expect(report.scannedFiles).toBeGreaterThan(50);
    expect(report.violations).toEqual([]);
  });
});
