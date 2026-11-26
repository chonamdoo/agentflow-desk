import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { describe, expect, it, vi } from "vitest";
import {
  collectDarwinDescendants,
  isElectronRuntime,
  killTree,
  MAX_RUN_OUTPUT_BYTES,
  ownNodeEnv,
  parseDarwinPsTable,
  quoteCmdArg,
  resolveExecutable,
  runCommand,
  scriptFromCmdShim,
  scriptRuntime,
  spawnArgs,
  spawnResolved,
  survivingDarwinDescendantPids,
} from "../src/util/exec";

describe("the desktop app's runtime", () => {
  const electron = { ...process.versions, electron: "45.2.3" } as NodeJS.ProcessVersions;

  it("runs CodeDen's own scripts on the Electron binary as Node.js", () => {
    expect(isElectronRuntime(process.versions)).toBe(false);
    expect(isElectronRuntime(electron)).toBe(true);
    expect(ownNodeEnv({ A: "1" }, electron)).toEqual({ A: "1", ELECTRON_RUN_AS_NODE: "1" });
    expect(ownNodeEnv({ A: "1" }, process.versions)).toEqual({ A: "1" });
  });

  it("uses this Node.js for user scripts outside the desktop app", () => {
    expect(scriptRuntime()).toEqual({ path: process.execPath, electron: false });
  });
});

import { compareVersions, parseVersion } from "../src/util/version";

const NPM_SHIM = `@ECHO off
GOTO start
:find_dp0
SET dp0=%~dp0
EXIT /b
:start
SETLOCAL
CALL :find_dp0
endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js" %*
`;

const PNPM_SHIM = `@SETLOCAL
@IF EXIST "%~dp0\\node.exe" (
  "%~dp0\\node.exe"  "%~dp0\\global\\5\\node_modules\\tool\\dist\\cli.mjs" %*
) ELSE (
  node  "%~dp0\\global\\5\\node_modules\\tool\\dist\\cli.mjs" %*
)`;

describe("Windows shims", () => {
  it("extracts the script from npm and pnpm cmd shims", () => {
    expect(scriptFromCmdShim("C:\\npm\\codex.cmd", NPM_SHIM)).toBe(
      "C:\\npm\\node_modules\\@openai\\codex\\bin\\codex.js",
    );
    expect(scriptFromCmdShim("C:\\pnpm\\tool.cmd", PNPM_SHIM)).toBe(
      "C:\\pnpm\\global\\5\\node_modules\\tool\\dist\\cli.mjs",
    );
    expect(scriptFromCmdShim("C:\\x\\a.cmd", "@echo off\r\nfoo.exe %*")).toBeUndefined();
  });

  it("quotes cmd.exe arguments", () => {
    expect(quoteCmdArg("plain")).toBe("plain");
    expect(quoteCmdArg("has space")).toBe('"has space"');
    expect(quoteCmdArg('a"b')).toBe('"a^"b"');
    expect(quoteCmdArg("")).toBe('""');
  });

  it("runs node scripts with the current node", () => {
    const [file, args] = spawnArgs({ kind: "node-script", path: "x.cmd", script: "x.js" }, ["--v"]);
    expect(file).toBe(process.execPath);
    expect(args).toEqual(["x.js", "--v"]);
  });
});

describe("resolveExecutable", () => {
  it("finds executables on PATH with PATHEXT on Windows and classifies shims", () => {
    const dir = mkdtempSync(path.join(tmpdir(), "cd-exec-"));
    mkdirSync(path.join(dir, "node_modules", "@openai", "codex", "bin"), { recursive: true });
    writeFileSync(path.join(dir, "node_modules", "@openai", "codex", "bin", "codex.js"), "");
    writeFileSync(path.join(dir, "codex.cmd"), NPM_SHIM);
    writeFileSync(path.join(dir, "tool.exe"), "");
    writeFileSync(path.join(dir, "other.bat"), "@echo off");
    const opts = { pathEnv: dir, pathExt: ".EXE;.CMD;.BAT", platform: "win32" as const };
    if (process.platform === "win32") {
      expect(resolveExecutable("codex", opts)).toMatchObject({ kind: "node-script" });
      expect(resolveExecutable("tool", opts)).toMatchObject({ kind: "native" });
      expect(resolveExecutable("other", opts)).toMatchObject({ kind: "shell-script" });
    }
    expect(resolveExecutable("missing-tool-xyz", opts)).toBeUndefined();
  });

  it("runs a real command with a timeout", async () => {
    const node = { kind: "native" as const, path: process.execPath };
    const ok = await runCommand(node, ["-e", "console.log('v1.2.3')"]);
    expect(ok.code).toBe(0);
    expect(parseVersion(ok.stdout)).toBe("1.2.3");
    const slow = await runCommand(node, ["-e", "setTimeout(()=>{}, 5000)"], { timeoutMs: 200 });
    expect(slow.timedOut).toBe(true);
    const missing = await runCommand({ kind: "native", path: "/no/such/binary" }, []);
    expect(missing.error).toBeDefined();
  });

  it("bounds stdout and stderr to MAX_RUN_OUTPUT_BYTES and strips raw process.env secrets by default", async () => {
    const node = { kind: "native" as const, path: process.execPath };
    const large = await runCommand(node, [
      "-e",
      `process.stdout.write("A".repeat(${MAX_RUN_OUTPUT_BYTES + 4096}) + "TAIL_OUT");
       process.stderr.write("B".repeat(${MAX_RUN_OUTPUT_BYTES + 4096}) + "TAIL_ERR");`,
    ]);
    expect(large.code).toBe(0);
    expect(Buffer.byteLength(large.stdout, "utf8")).toBeLessThanOrEqual(MAX_RUN_OUTPUT_BYTES);
    expect(Buffer.byteLength(large.stderr, "utf8")).toBeLessThanOrEqual(MAX_RUN_OUTPUT_BYTES);
    expect(large.stdout.endsWith("TAIL_OUT")).toBe(true);
    expect(large.stderr.endsWith("TAIL_ERR")).toBe(true);

    const dir = mkdtempSync(path.join(tmpdir(), "cd-exec-env-"));
    const outFile = path.join(dir, "env.json");
    const savedGithub = process.env.GITHUB_TOKEN;
    const savedCodeden = process.env.CODEDEN_HOME;
    const savedElectron = process.env.ELECTRON_RUN_AS_NODE;
    process.env.GITHUB_TOKEN = "ghp-leak-test";
    process.env.CODEDEN_HOME = "/tmp/codeden-secret";
    process.env.ELECTRON_RUN_AS_NODE = "1";
    try {
      const envRes = await runCommand(node, [
        "-e",
        `require("node:fs").writeFileSync(${JSON.stringify(outFile)}, JSON.stringify(process.env))`,
      ]);
      expect(envRes.code).toBe(0);
      const childEnv = JSON.parse(readFileSync(outFile, "utf8")) as Record<string, string>;
      expect(childEnv).not.toHaveProperty("GITHUB_TOKEN");
      expect(childEnv).not.toHaveProperty("CODEDEN_HOME");
      expect(childEnv).not.toHaveProperty("ELECTRON_RUN_AS_NODE");
    } finally {
      if (savedGithub === undefined) delete process.env.GITHUB_TOKEN;
      else process.env.GITHUB_TOKEN = savedGithub;
      if (savedCodeden === undefined) delete process.env.CODEDEN_HOME;
      else process.env.CODEDEN_HOME = savedCodeden;
      if (savedElectron === undefined) delete process.env.ELECTRON_RUN_AS_NODE;
      else process.env.ELECTRON_RUN_AS_NODE = savedElectron;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("versions", () => {
  it("parses and compares", () => {
    expect(parseVersion("2.1.318 (Claude Code)")).toBe("2.1.318");
    expect(parseVersion("codex-cli 0.160.1")).toBe("0.160.1");
    expect(compareVersions("2.1.318", "2.1.250")).toBeGreaterThan(0);
    expect(compareVersions("0.99.0", "0.160.0")).toBeLessThan(0);
    expect(compareVersions("1.0.0", "1.0.0")).toBe(0);
  });
});

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

describe("darwin descendant-tracking killTree", () => {
  it("matches surviving descendants by exact lstart and skips reused or unrelated PIDs", () => {
    const initial = parseDarwinPsTable(
      [
        "  100     1 Tue Nov 24 13:32:28 2026",
        "  200   100 Tue Nov 24 13:32:29 2026",
        "  300   200 Tue Nov 24 13:32:30 2026",
        "  400     1 Tue Nov 24 13:32:31 2026",
      ].join("\n"),
    );
    const snapshot = collectDarwinDescendants(100, initial);
    expect(snapshot).toEqual([
      { pid: 200, lstart: "Tue Nov 24 13:32:29 2026" },
      { pid: 300, lstart: "Tue Nov 24 13:32:30 2026" },
    ]);

    const after = parseDarwinPsTable(
      [
        "  200     1 Tue Nov 24 13:32:35 2026",
        "  300     1 Tue Nov 24 13:32:30 2026",
        "  400     1 Tue Nov 24 13:32:31 2026",
      ].join("\n"),
    );
    expect(survivingDarwinDescendantPids(snapshot, after)).toEqual([300]);
  });

  it("kills a detached/setsid grandchild on darwin while leaving unrelated PIDs untouched", async () => {
    if (process.platform !== "darwin") return;
    const dir = mkdtempSync(path.join(tmpdir(), "cd-darwin-killtree-"));
    const grandchildPidFile = path.join(dir, "grandchild.pid");
    const node = { kind: "native" as const, path: process.execPath };
    let grandchildPid: number | undefined;

    const unrelated = spawnResolved(
      node,
      ["-e", "setInterval(() => {}, 1000)"],
      { stdio: ["ignore", "ignore", "ignore"] },
      { ownedProcessGroup: true },
    );
    const parent = spawnResolved(
      node,
      [
        "-e",
        `const { spawn } = require("node:child_process");
         const { writeFileSync } = require("node:fs");
         const gc = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
           detached: true,
           stdio: "ignore",
         });
         writeFileSync(${JSON.stringify(grandchildPidFile)}, String(gc.pid));
         setInterval(() => {}, 1000);`,
      ],
      { stdio: ["ignore", "ignore", "ignore"] },
      { ownedProcessGroup: true },
    );

    try {
      await vi.waitFor(() => expect(existsSync(grandchildPidFile)).toBe(true), { timeout: 3_000 });
      grandchildPid = Number(readFileSync(grandchildPidFile, "utf8").trim());
      expect(grandchildPid).toBeGreaterThan(1);
      expect(isPidAlive(grandchildPid)).toBe(true);
      expect(unrelated.pid).toBeGreaterThan(1);
      expect(isPidAlive(unrelated.pid as number)).toBe(true);

      const parentExited = new Promise<void>((resolve) => parent.once("exit", () => resolve()));
      killTree(parent, { graceMs: 150 });
      await parentExited;
      await vi.waitFor(() => expect(isPidAlive(grandchildPid as number)).toBe(false), {
        timeout: 3_000,
      });
      expect(isPidAlive(unrelated.pid as number)).toBe(true);
    } finally {
      for (const pid of [parent.pid, grandchildPid, unrelated.pid]) {
        if (pid !== undefined && pid > 1) {
          try {
            process.kill(pid, "SIGKILL");
          } catch {
            // already exited
          }
        }
      }
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
