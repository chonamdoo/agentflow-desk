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

const PREVIEW_SPEC = "../../../../../design/tokens/preview.json";
const WEB_SHELL_SPEC = "../../../../../design/tokens/web-shell.json";
const NAMES_SPEC = "../../../../../design/ui/agentflow/assets/profiles/names.json";

const SSOT_CONSUMER_SOURCES = {
  "apps/web/src/lib/shell-metrics.ts": [
    `import palette from "${PREVIEW_SPEC}";`,
    `import shellMetrics from "${WEB_SHELL_SPEC}";`,
    "export const metrics = [palette, shellMetrics];",
  ].join("\n"),
  "apps/web/src/lib/bot-profiles.ts": [
    `import names from "${NAMES_SPEC}";`,
    "export const botProfiles = names;",
  ].join("\n"),
};

const SSOT_DATA_FILES = {
  "design/tokens/preview.json": '{ "light": {}, "dark": {} }\n',
  "design/tokens/web-shell.json": '{ "glassDialog": {} }\n',
  "design/ui/agentflow/assets/profiles/names.json": '["circle"]\n',
};

function withPrefix(prefix, files) {
  return Object.fromEntries(
    Object.entries(files).map(([rel, content]) => [`${prefix}${rel}`, content]),
  );
}

function violationSummary(violations) {
  return violations.map((v) => ({
    ruleId: v.ruleId,
    file: v.file,
    line: v.line,
    specifier: v.specifier,
  }));
}

function serverOrRunner(file, line, specifier) {
  return { ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_SERVER_OR_RUNNER, file, line, specifier };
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

  it("rejects direct and subpath @codeden/desktop imports while allowing @codeden/contracts", () => {
    const src = [
      'import type { CodedenDesktopApi } from "@codeden/contracts";',
      'import { legacyDesktop } from "@codeden/desktop";',
      'import { preloadApi } from "@codeden/desktop/preload";',
      'import { mainWin } from "../../../desktop/src/main/window";',
      "export type Api = CodedenDesktopApi;",
      "export const used = [legacyDesktop, preloadApi, mainWin];",
    ].join("\n");

    const violations = scanSourceForElectronBoundaries(src, "apps/web/src/components/bad-desk.ts");
    expect(violationSummary(violations)).toEqual([
      serverOrRunner("apps/web/src/components/bad-desk.ts", 2, "@codeden/desktop"),
      serverOrRunner("apps/web/src/components/bad-desk.ts", 3, "@codeden/desktop/preload"),
      serverOrRunner("apps/web/src/components/bad-desk.ts", 4, "../../../desktop/src/main/window"),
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

    for (const [rel, content] of Object.entries(SSOT_DATA_FILES)) {
      mkdirSync(dirname(join(repo, rel)), { recursive: true });
      writeFileSync(join(repo, rel), content, "utf8");
    }
    const regularImporter = join(appDir, "apps/web/src/lib/regular-json.ts");
    mkdirSync(dirname(regularImporter), { recursive: true });
    writeFileSync(
      regularImporter,
      [
        `import palette from "${PREVIEW_SPEC}" with { type: "json" };`,
        `import shellMetrics from "${WEB_SHELL_SPEC}" with { type: "json" };`,
        "export const metrics = [palette, shellMetrics];",
      ].join("\n"),
      "utf8",
    );
    symlinkSync(regularImporter, join(appDir, "apps/web/src/lib/linked-json.ts"));
    const importerLinkRes = runCli(["--root", appDir, "--diff", "HEAD", "--json"]);
    expect(importerLinkRes.status).toBe(1);
    const importerLinkJson = JSON.parse(importerLinkRes.stdout);
    expect(importerLinkJson.ok).toBe(false);
    expect(importerLinkJson.scannedFiles).toBe(4);
    expect(violationSummary(importerLinkJson.violations)).toEqual([
      serverOrRunner("apps/web/src/lib/linked-json.ts", 1, PREVIEW_SPEC),
      serverOrRunner("apps/web/src/lib/linked-json.ts", 2, WEB_SHELL_SPEC),
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_NODE_BUILTIN,
        file: "apps/web/src/tracked.ts",
        line: 1,
        specifier: "node:fs",
      },
      {
        ruleId: ELECTRON_BOUNDARY_RULES.RENDERER_NO_ELECTRON,
        file: "apps/web/src/untracked-new.ts",
        line: 1,
        specifier: "electron",
      },
    ]);
  });

  it("#2474: permits the three canonical SSOT JSON data imports only after a real file identity check", () => {
    const root = createTempTree({
      ...withPrefix("app/", SSOT_CONSUMER_SOURCES),
      ...SSOT_DATA_FILES,
    });

    const report = scanElectronBoundaries({ rootDir: join(root, "app") });
    expect(report.ok).toBe(true);
    expect(report.scannedFiles).toBe(2);
    expect(report.violations).toEqual([]);

    const unverified = Object.entries(SSOT_CONSUMER_SOURCES).flatMap(([rel, source]) =>
      scanSourceForElectronBoundaries(source, rel),
    );
    expect(violationSummary(unverified)).toEqual([
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 1, PREVIEW_SPEC),
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 2, WEB_SHELL_SPEC),
      serverOrRunner("apps/web/src/lib/bot-profiles.ts", 1, NAMES_SPEC),
    ]);
  });

  it("#2474: still flags query, fragment, wrong target, extra traversal, backslash, re-export, dynamic, unsupported attribute, and server references", () => {
    const backslashSpec = String.raw`..\..\..\..\..\design\tokens\preview.json`;
    const negatives = [
      `import a from "${PREVIEW_SPEC}?raw";`,
      `import b from "${WEB_SHELL_SPEC}#frag";`,
      'import c from "../../../../../design/tokens/other.json";',
      'import d from "../../../../../design/tokens/preview.js";',
      'import e from "../../../../../design/tokens/../tokens/preview.json";',
      'import f from "./../../../../../design/tokens/preview.json";',
      'import g from "../../lib/../../../../design/tokens/preview.json";',
      String.raw`import h from "..\\..\\..\\..\\..\\design\\tokens\\preview.json";`,
      'import k from "../../../server/src/config.json";',
      'import { startServer } from "@codeden/server";',
      `export { default as i } from "${WEB_SHELL_SPEC}";`,
      `export const j = import("${NAMES_SPEC}");`,
      `import l from "${PREVIEW_SPEC}" with { type: "text" };`,
      "export const used = [a, b, c, d, e, f, g, h, k, l, startServer];",
    ].join("\n");
    const root = createTempTree({
      ...withPrefix("app/", SSOT_CONSUMER_SOURCES),
      "app/apps/web/src/lib/negatives.ts": negatives,
      "app/apps/server/src/config.json": '{ "secret": "x" }\n',
      ...SSOT_DATA_FILES,
      "design/tokens/other.json": "{}\n",
      "design/tokens/preview.js": "export default {};\n",
    });

    const report = scanElectronBoundaries({ rootDir: join(root, "app") });
    const file = "apps/web/src/lib/negatives.ts";
    expect(report.ok).toBe(false);
    expect(report.scannedFiles).toBe(3);
    expect(violationSummary(report.violations)).toEqual([
      serverOrRunner(file, 1, `${PREVIEW_SPEC}?raw`),
      serverOrRunner(file, 2, `${WEB_SHELL_SPEC}#frag`),
      serverOrRunner(file, 3, "../../../../../design/tokens/other.json"),
      serverOrRunner(file, 4, "../../../../../design/tokens/preview.js"),
      serverOrRunner(file, 5, "../../../../../design/tokens/../tokens/preview.json"),
      serverOrRunner(file, 6, "./../../../../../design/tokens/preview.json"),
      serverOrRunner(file, 7, "../../lib/../../../../design/tokens/preview.json"),
      serverOrRunner(file, 8, backslashSpec),
      serverOrRunner(file, 9, "../../../server/src/config.json"),
      serverOrRunner(file, 10, "@codeden/server"),
      serverOrRunner(file, 11, WEB_SHELL_SPEC),
      serverOrRunner(file, 12, NAMES_SPEC),
      serverOrRunner(file, 13, PREVIEW_SPEC),
    ]);
  });

  it("#2474: accepts the standard JSON import attribute but refuses deferred phase imports of canonical data", () => {
    const file = "apps/web/src/lib/deferred.ts";
    const root = createTempTree({
      [`app/${file}`]: [
        `import defer * as deferredPalette from "${PREVIEW_SPEC}";`,
        `import shellMetrics from "${WEB_SHELL_SPEC}" with { type: "json" };`,
        "export const used = [deferredPalette, shellMetrics];",
      ].join("\n"),
      ...SSOT_DATA_FILES,
    });

    const report = scanElectronBoundaries({ rootDir: join(root, "app") });
    expect(report.ok).toBe(false);
    expect(report.scannedFiles).toBe(1);
    expect(violationSummary(report.violations)).toEqual([serverOrRunner(file, 1, PREVIEW_SPEC)]);
  });

  it("#2474: fails closed when a canonical data file is missing or is not plain JSON", () => {
    const root = createTempTree({
      ...withPrefix("app/", SSOT_CONSUMER_SOURCES),
      "design/tokens/preview.json": "export default { light: {}, dark: {} };\n",
      "design/ui/agentflow/assets/profiles/names.json":
        SSOT_DATA_FILES["design/ui/agentflow/assets/profiles/names.json"],
    });

    const report = scanElectronBoundaries({ rootDir: join(root, "app") });
    expect(report.ok).toBe(false);
    expect(violationSummary(report.violations)).toEqual([
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 1, PREVIEW_SPEC),
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 2, WEB_SHELL_SPEC),
    ]);
  });

  it("#2474: refuses canonical data paths that escape through a symlinked file or symlinked parent", () => {
    const fileLinkRoot = createTempTree({
      ...withPrefix("app/", SSOT_CONSUMER_SOURCES),
      "outside/preview.json": SSOT_DATA_FILES["design/tokens/preview.json"],
      "design/tokens/web-shell.json": SSOT_DATA_FILES["design/tokens/web-shell.json"],
      "design/ui/agentflow/assets/profiles/names.json":
        SSOT_DATA_FILES["design/ui/agentflow/assets/profiles/names.json"],
    });
    symlinkSync(
      join(fileLinkRoot, "outside/preview.json"),
      join(fileLinkRoot, "design/tokens/preview.json"),
    );
    const fileLinkReport = scanElectronBoundaries({ rootDir: join(fileLinkRoot, "app") });
    expect(violationSummary(fileLinkReport.violations)).toEqual([
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 1, PREVIEW_SPEC),
    ]);

    const parentLinkRoot = createTempTree({
      ...withPrefix("app/", SSOT_CONSUMER_SOURCES),
      "outside/tokens/preview.json": SSOT_DATA_FILES["design/tokens/preview.json"],
      "outside/tokens/web-shell.json": SSOT_DATA_FILES["design/tokens/web-shell.json"],
      "design/ui/agentflow/assets/profiles/names.json":
        SSOT_DATA_FILES["design/ui/agentflow/assets/profiles/names.json"],
    });
    symlinkSync(join(parentLinkRoot, "outside/tokens"), join(parentLinkRoot, "design/tokens"));
    const parentLinkReport = scanElectronBoundaries({ rootDir: join(parentLinkRoot, "app") });
    expect(violationSummary(parentLinkReport.violations)).toEqual([
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 1, PREVIEW_SPEC),
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 2, WEB_SHELL_SPEC),
    ]);
  });

  it("#2474: resolves data files against the real --root directory, not a symlinked alias", () => {
    const root = createTempTree({
      ...withPrefix("real/app/", SSOT_CONSUMER_SOURCES),
      ...withPrefix("alias/", SSOT_DATA_FILES),
    });
    const aliasApp = join(root, "alias/app");
    symlinkSync(join(root, "real/app"), aliasApp);

    const aliasRes = runCli(["--root", aliasApp, "--json"]);
    expect(aliasRes.status).toBe(1);
    expect(violationSummary(JSON.parse(aliasRes.stdout).violations)).toEqual([
      serverOrRunner("apps/web/src/lib/bot-profiles.ts", 1, NAMES_SPEC),
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 1, PREVIEW_SPEC),
      serverOrRunner("apps/web/src/lib/shell-metrics.ts", 2, WEB_SHELL_SPEC),
    ]);

    for (const [rel, content] of Object.entries(withPrefix("real/", SSOT_DATA_FILES))) {
      mkdirSync(dirname(join(root, rel)), { recursive: true });
      writeFileSync(join(root, rel), content, "utf8");
    }
    const realRes = runCli(["--root", aliasApp, "--json"]);
    expect(realRes.status).toBe(0);
    const realJson = JSON.parse(realRes.stdout);
    expect(realJson.ok).toBe(true);
    expect(realJson.scannedFiles).toBe(2);
  });

  it("audits the real repo: 0 boundary violations across apps/web/src when apps/desktop is absent", () => {
    const report = scanElectronBoundaries({ rootDir: APP_ROOT });
    expect(report.ok).toBe(true);
    expect(report.scannedFiles).toBeGreaterThan(50);
    expect(report.violations).toEqual([]);
  });
});
