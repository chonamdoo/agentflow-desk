import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { applyLoginShellPath } from "@codeden/providers";
import { afterEach, describe, expect, it } from "vitest";
import {
  af,
  createAfInvoker,
  defaultTimeoutMs,
  resetDefaultAfInvoker,
  scopeExecArgv,
} from "../../src/af/invoke";
import {
  AfToolsError,
  diagnoseAfExit,
  isLoginShellPathApplied,
  markLoginShellPathApplied,
  parseProjectAddOutput,
  readToolsLock,
  resetLoginShellPathApplied,
} from "../../src/af/tools";

const tempDirs: string[] = [];
const lockedPermissions: string[] = [];

function createTempDir(prefix = "afdesk-c3-"): string {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
}

function writeExecutable(filePath: string, content: string): string {
  mkdirSync(dirname(filePath), { recursive: true });
  writeFileSync(filePath, content, "utf8");
  chmodSync(filePath, 0o755);
  return filePath;
}

function writeToolsLock(stateRoot: string, afPath: string): string {
  mkdirSync(stateRoot, { recursive: true });
  const lockPath = join(stateRoot, "tools.lock.json");
  writeFileSync(
    lockPath,
    JSON.stringify({
      schema: 1,
      af: { path: afPath, sha256: "stub-sha256", version: "2.0.0-stub" },
      providers: {
        claude: { path: "/usr/local/bin/claude-stub", sha256: "claude-sha" },
        codex: null,
      },
      path_env: "/usr/local/bin:/usr/bin:/bin",
    }),
    "utf8",
  );
  return lockPath;
}

function readCallsLog(homeDir: string): Array<Record<string, unknown>> {
  const logPath = join(homeDir, "af-calls.jsonl");
  if (!existsSync(logPath)) return [];
  return readFileSync(logPath, "utf8")
    .split(/\r?\n/)
    .filter((line) => line.trim().length > 0)
    .map((line) => JSON.parse(line) as Record<string, unknown>);
}

afterEach(() => {
  resetDefaultAfInvoker();
  resetLoginShellPathApplied();
  while (lockedPermissions.length > 0) {
    const filePath = lockedPermissions.pop();
    if (filePath && existsSync(filePath)) {
      chmodSync(filePath, 0o600);
    }
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("C3 af invoker and tools lock (fake executable stubs; real AF_SEAM_BIN runs in C9)", () => {
  it("uses locked path, not PATH", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const pathBinDir = join(root, "path-bin");
    const lockedBinDir = join(root, "locked-bin");
    const pathMarker = join(root, "wrong-path-ran");

    writeExecutable(
      join(pathBinDir, "af"),
      `#!/bin/sh
echo "WRONG" > "${pathMarker}"
echo '{"from":"path"}'
exit 99
`,
    );

    const lockedAf = writeExecutable(
      join(lockedBinDir, "af"),
      `#!/bin/sh
printf '{"from":"locked","args":%s}\n' "$#"
exit 0
`,
    );

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: {
        HOME: homeDir,
        PATH: `${pathBinDir}:/usr/bin:/bin`,
        AGENT_FLOW_STATE_ROOT: stateRoot,
      },
      platform: "darwin",
    });

    const result = await invoker.af({
      argv: ["status", "--board"],
      cwd: root,
      kind: "read",
    });

    expect(result.code).toBe(0);
    expect(result.timedOut).toBe(false);
    expect(JSON.parse(result.stdout)).toEqual({ from: "locked", args: 2 });
    expect(existsSync(pathMarker)).toBe(false);

    const calls = readCallsLog(homeDir);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.exe).toBe(lockedAf);
  });

  it("gui-like env resolves AGENT_FLOW_STATE_ROOT once via login-shell af state-root", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const xdgStateHome = join(root, "custom-xdg-state");
    const expectedStateRoot = join(xdgStateHome, "agent-flow");
    const shellBinDir = join(root, "shell-bin");
    const lockedBinDir = join(root, "locked-bin");
    const stateRootCallsLog = join(root, "state-root-calls.log");
    const invokedStateRootsLog = join(root, "invoked-state-roots.log");

    mkdirSync(homeDir, { recursive: true });

    writeExecutable(
      join(shellBinDir, "af"),
      `#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '%s\n' "$PWD" >> "${stateRootCallsLog}"
  printf '{"resolved":"%s/agent-flow","source":"xdg"}\n' "$XDG_STATE_HOME"
  exit 0
fi
exit 98
`,
    );

    const lockedAf = writeExecutable(
      join(lockedBinDir, "af"),
      `#!/bin/sh
printf '%s\n' "$AGENT_FLOW_STATE_ROOT" >> "${invokedStateRootsLog}"
printf '{"ok":true,"state_root":"%s"}\n' "$AGENT_FLOW_STATE_ROOT"
exit 0
`,
    );

    writeToolsLock(expectedStateRoot, lockedAf);

    const fakeShell = writeExecutable(
      join(root, "fake-login-shell"),
      `#!/bin/sh
echo "motd noise"
export XDG_STATE_HOME="${xdgStateHome}"
export PATH="${shellBinDir}:/usr/bin:/bin"
eval "$4"
`,
    );

    const guiEnv: NodeJS.ProcessEnv = {
      HOME: homeDir,
      USER: "tester",
      SHELL: fakeShell,
      PATH: "/usr/bin:/bin:/usr/sbin:/sbin",
    };

    await applyLoginShellPath({ platform: "darwin", env: guiEnv });
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: guiEnv,
      platform: "darwin",
    });

    const first = await invoker.af({ argv: ["status", "--board"], cwd: root, kind: "read" });
    const second = await invoker.af({ argv: ["doctor"], cwd: root, kind: "read" });

    expect(first.code).toBe(0);
    expect(second.code).toBe(0);
    expect(JSON.parse(first.stdout)).toEqual({ ok: true, state_root: expectedStateRoot });
    expect(readFileSync(stateRootCallsLog, "utf8").trim().split(/\r?\n/)).toEqual([homeDir]);
    expect(readFileSync(invokedStateRootsLog, "utf8").trim().split(/\r?\n/)).toEqual([
      expectedStateRoot,
      expectedStateRoot,
    ]);

    const overrideStateRoot = join(root, "override-state");
    writeToolsLock(overrideStateRoot, lockedAf);
    const invokerWithEnvOverride = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { ...guiEnv, AGENT_FLOW_STATE_ROOT: overrideStateRoot },
      platform: "darwin",
    });
    const third = await invokerWithEnvOverride.af({
      argv: ["status", "--board"],
      cwd: root,
      kind: "read",
    });
    expect(third.code).toBe(0);
    expect(JSON.parse(third.stdout)).toEqual({ ok: true, state_root: overrideStateRoot });
    expect(readFileSync(stateRootCallsLog, "utf8").trim().split(/\r?\n/)).toHaveLength(1);
  });

  it("write deadline sends SIGTERM then SIGKILL after 2s and writes no tombstone", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const controlDir = join(root, "control");
    const termMarker = join(root, "got-sigterm");
    mkdirSync(controlDir, { recursive: true });

    const stuckAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
process.on("SIGTERM", () => {
  fs.writeFileSync(${JSON.stringify(termMarker)}, "term");
});
setInterval(() => {}, 1000);
`,
    );
    spawnSync(stuckAf, ["--probe"]);

    writeToolsLock(stateRoot, stuckAf);
    markLoginShellPathApplied();

    expect(defaultTimeoutMs({ kind: "read", argv: ["status"] })).toBe(10_000);
    expect(defaultTimeoutMs({ kind: "write", argv: ["pause", "--run", "r1"] })).toBe(60_000);
    expect(defaultTimeoutMs({ kind: "write", argv: ["start", "--origin", "card:1"] })).toBe(
      600_000,
    );
    expect(defaultTimeoutMs({ kind: "write", argv: ["hold", "--global", "--pause"] })).toBe(
      600_000,
    );
    expect(defaultTimeoutMs({ kind: "write", argv: ["--project", "p1", "hold", "--global"] })).toBe(
      600_000,
    );

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    const startedAt = Date.now();
    const result = await invoker.af({
      argv: ["pause", "--run", "run-1"],
      cwd: root,
      kind: "write",
      timeoutMs: 500,
    });
    const elapsedMs = Date.now() - startedAt;

    expect(result.timedOut).toBe(true);
    expect(result.code).not.toBe(0);
    expect(existsSync(termMarker)).toBe(true);
    expect(elapsedMs).toBeGreaterThanOrEqual(2_300);
    expect(elapsedMs).toBeLessThan(8_000);

    const calls = readCallsLog(homeDir);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv).toEqual(["pause", "--run", "run-1"]);
    expect(existsSync(join(controlDir, "control.jsonl"))).toBe(false);
  }, 15_000);

  it("logs every call to <home>/af-calls.jsonl with exact schema", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
if [ "$1" = "fail" ]; then
  exit 2
fi
echo '{"ok":true}'
exit 0
`,
    );

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    await invoker.af({ argv: ["status", "--all", "--board"], cwd: root, kind: "read" });
    await invoker.af({
      argv: ["abort", "--run", "r1"],
      cwd: root,
      kind: "write",
      human: true,
    });
    await invoker.af({ argv: ["fail"], cwd: root, kind: "write", human: false });

    const calls = readCallsLog(homeDir);
    expect(calls).toEqual([
      {
        seq: 1,
        kind: "read",
        argv: ["status", "--all", "--board"],
        exe: lockedAf,
        code: 0,
        human: false,
      },
      {
        seq: 2,
        kind: "write",
        argv: ["abort", "--run", "r1"],
        exe: lockedAf,
        code: 0,
        human: true,
      },
      {
        seq: 3,
        kind: "write",
        argv: ["fail"],
        exe: lockedAf,
        code: 2,
        human: false,
      },
    ]);
  });

  it("human marker only on route calls and stripped otherwise", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
printf '%s\n' "\${AF_HUMAN_SURFACE:-unset}"
`,
    );

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: {
        HOME: homeDir,
        AGENT_FLOW_STATE_ROOT: stateRoot,
        AF_HUMAN_SURFACE: "1",
      },
      platform: "darwin",
    });

    const projectorCall = await invoker.af({
      argv: ["status", "--all", "--board"],
      cwd: root,
      kind: "read",
    });
    const attachCall = await invoker.af({
      argv: ["reconcile", "--all"],
      cwd: root,
      kind: "write",
      human: false,
    });
    const routeCall = await invoker.af({
      argv: ["pause", "--run", "r1"],
      cwd: root,
      kind: "write",
      human: true,
    });

    expect(projectorCall.stdout.trim()).toBe("unset");
    expect(attachCall.stdout.trim()).toBe("unset");
    expect(routeCall.stdout.trim()).toBe("1");
  });

  it("project add is one call and shows kit, and surfaces kit_upgrade_blocked on exit 78", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const freshRepo = join(root, "fresh-repo");
    const busyOldRepo = join(root, "busy-old-repo");
    mkdirSync(homeDir, { recursive: true });
    mkdirSync(freshRepo, { recursive: true });
    mkdirSync(busyOldRepo, { recursive: true });

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
if [ "$1" = "project" ] && [ "$2" = "add" ] && [ "$3" = "${freshRepo}" ]; then
  echo '{"project":{"id":"proj12345678","path":"${freshRepo}"},"added":true,"kit":{"action":"installed","version":"2.0.0-alpha.0","capabilities":["afdesk/1","afdesk/2"]}}'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ] && [ "$3" = "${busyOldRepo}" ]; then
  echo 'af: kit_upgrade_blocked: 1 unfinished run uses an older kit' >&2
  exit 78
fi
exit 1
`,
    );

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    const installResult = await invoker.af({
      argv: ["project", "add", freshRepo],
      cwd: homeDir,
      kind: "write",
      human: true,
    });
    expect(installResult.code).toBe(0);
    const parsedInstall = parseProjectAddOutput(installResult);
    expect(parsedInstall).toEqual({
      ok: true,
      project: { id: "proj12345678", path: freshRepo },
      added: true,
      kit: {
        action: "installed",
        version: "2.0.0-alpha.0",
        capabilities: ["afdesk/1", "afdesk/2"],
      },
    });

    const blockedResult = await invoker.af({
      argv: ["project", "add", busyOldRepo],
      cwd: homeDir,
      kind: "write",
      human: true,
    });
    expect(blockedResult.code).toBe(78);
    expect(parseProjectAddOutput(blockedResult)).toEqual({
      ok: false,
      exitCode: 78,
      diagnostic: {
        code: "kit_upgrade_blocked",
        exitCode: 78,
        message: "af: kit_upgrade_blocked: 1 unfinished run uses an older kit",
        hint: "Finish or abort unfinished runs in this repository, then run `af project add` or `af install`.",
      },
      stderr: "af: kit_upgrade_blocked: 1 unfinished run uses an older kit\n",
    });
    expect(diagnoseAfExit(blockedResult)?.code).toBe("kit_upgrade_blocked");

    const calls = readCallsLog(homeDir);
    expect(calls).toHaveLength(2);
    expect(calls[0]?.argv).toEqual(["project", "add", freshRepo]);
    expect(calls[1]?.argv).toEqual(["project", "add", busyOldRepo]);
  });

  it("start line callback fires on requested line before completion and builds scopeExecArgv", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
echo '{"requested":"req-1","origin":"card:c1","run":"run-1"}'
sleep 0.2
echo '{"run":"run-1","started":true}'
exit 0
`,
    );

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    const seenLines: string[] = [];
    let resolved = false;
    let lineSawBeforeResolve = false;

    const callPromise = invoker.af({
      argv: ["start", "--request-id", "req-1", "--origin", "card:c1", "fix bug"],
      cwd: root,
      kind: "write",
      human: true,
      onLine: (line) => {
        seenLines.push(line);
        if (line.includes('"requested"') && !resolved) {
          lineSawBeforeResolve = true;
        }
      },
    });

    const result = await callPromise;
    resolved = true;

    expect(result.code).toBe(0);
    expect(lineSawBeforeResolve).toBe(true);
    expect(seenLines).toEqual([
      '{"requested":"req-1","origin":"card:c1","run":"run-1"}',
      '{"run":"run-1","started":true}',
    ]);

    expect(scopeExecArgv("run-1", "t1", 2, "/tmp/status.json", ["claude", "--print"])).toEqual([
      "scope",
      "exec",
      "--run",
      "run-1",
      "--role",
      "worker",
      "--task",
      "t1",
      "--attempt",
      "2",
      "--status-file",
      "/tmp/status.json",
      "--",
      "claude",
      "--print",
    ]);
  });

  it("tools lock read after login path enforces ordering invariant and entrypoints", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const lockedAf = writeExecutable(join(root, "bin", "af"), "#!/bin/sh\nexit 0\n");
    writeToolsLock(stateRoot, lockedAf);

    resetLoginShellPathApplied();
    expect(isLoginShellPathApplied()).toBe(false);

    expect(() => readToolsLock(stateRoot, { platform: "darwin" })).toThrowError(AfToolsError);
    try {
      readToolsLock(stateRoot, { platform: "darwin" });
    } catch (error) {
      expect(error).toBeInstanceOf(AfToolsError);
      expect((error as AfToolsError).code).toBe("login_shell_path_required");
    }

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    await expect(
      invoker.af({ argv: ["status", "--board"], cwd: root, kind: "read" }),
    ).rejects.toMatchObject({ code: "login_shell_path_required" });

    await applyLoginShellPath({
      platform: "darwin",
      env: { PATH: "/usr/bin" },
      read: async () => null,
    });
    markLoginShellPathApplied();
    expect(readToolsLock(stateRoot, { platform: "darwin" }).af.path).toBe(lockedAf);

    const missingState = join(root, "missing-state");
    expect(() => readToolsLock(missingState, { platform: "darwin" })).toThrowError(
      /af tools resolve/,
    );

    const nonExecAf = join(root, "bin", "not-exec-af");
    writeFileSync(nonExecAf, "#!/bin/sh\nexit 0\n", "utf8");
    chmodSync(nonExecAf, 0o644);
    const badExecState = join(root, "bad-exec-state");
    writeToolsLock(badExecState, nonExecAf);
    expect(() => readToolsLock(badExecState, { platform: "darwin" })).toThrowError(
      /af tools resolve/,
    );

    const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
    const entrypoints = [
      "apps/server/src/dev.ts",
      "apps/desktop/src/server/serve.ts",
      "apps/cli/src/commands.ts",
      "apps/runner/src/main.ts",
    ];
    for (const rel of entrypoints) {
      const src = readFileSync(join(appRoot, rel), "utf8");
      const applyIdx = src.indexOf("applyLoginShellPath(");
      expect(applyIdx).toBeGreaterThan(-1);
      if (rel !== "apps/runner/src/main.ts") {
        const markIdx = src.indexOf("markLoginShellPathApplied(");
        expect(markIdx).toBeGreaterThan(applyIdx);
      }
      const startIdx = Math.max(src.indexOf("startServer("), src.indexOf("startRunner("));
      if (startIdx !== -1) {
        expect(applyIdx).toBeLessThan(startIdx);
      }
    }
  });

  it("no-af-outside-invoker rejects af/afx spawns outside invoke.ts and scope.ts", () => {
    const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
    const lintScript = join(appRoot, "scripts/lint-af-boundaries.mjs");
    const synthRoot = createTempDir("afdesk-lint-synth-");
    mkdirSync(join(synthRoot, "apps/server/src/af"), { recursive: true });
    mkdirSync(join(synthRoot, "apps/server/src/services"), { recursive: true });
    mkdirSync(join(synthRoot, "packages/providers/src/util"), { recursive: true });

    writeFileSync(
      join(synthRoot, "apps/server/src/af/invoke.ts"),
      'import { spawn } from "node:child_process";\nspawn("/abs/af", ["status"]);\n',
      "utf8",
    );
    writeFileSync(
      join(synthRoot, "packages/providers/src/util/scope.ts"),
      'import { spawn } from "node:child_process";\nspawn("af", ["scope", "exec"]);\n',
      "utf8",
    );

    const cleanSynth = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(cleanSynth.status).toBe(0);

    const cleanFile = join(synthRoot, "apps/server/src/services/clean.ts");
    writeFileSync(
      cleanFile,
      [
        'import "reflect-metadata";',
        'import type { ChildProcess } from "node:child_process";',
        "declare const app: { route: (p: string, h: unknown) => void };",
        "declare const db: { exec: (sql: string) => void };",
        "declare const join: (...p: string[]) => string;",
        "declare const stateRoot: string;",
        "declare const afPath: string;",
        "const re = /af/;",
        'app.route("/api/af", () => {});',
        'join(stateRoot, "tools.lock.json");',
        "re.exec(afPath);",
        "db.exec(\"SELECT 'af'\");",
        "export type Kept = ChildProcess;",
      ].join("\n"),
      "utf8",
    );
    const stillClean = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(stillClean.status).toBe(0);

    const badFile = join(synthRoot, "apps/server/src/services/rogue.ts");
    writeFileSync(
      badFile,
      [
        'import { spawn, exec, execFile, spawn as runIt } from "node:child_process";',
        'import * as cp from "node:child_process";',
        'import { execa } from "execa";',
        'spawn("af", ["abort"]);',
        'execFile("afx", ["status"]);',
        'runIt("sh", ["-c", "af status --board"]);',
        'spawn(resolveLockedAfPath(stateRoot), ["abort"]);',
        'execa("af", ["abort"]);',
        "exec('sh -c \"af abort\"');",
        'spawn("sh", ["-c", \'"/usr/local/bin/af" abort\']);',
        'spawn("sh", ["-c", "FOO=1 af abort"]);',
        'spawn("sh", ["-c", "exec af abort"]);',
        'spawn("sh", ["-c", `set -e\\n  exec af abort\\n`]);',
        'cp["spawn"]("af", ["abort"]);',
        'cp.spawn?.("af", ["abort"]);',
        '(0, spawn)("af", ["abort"]);',
      ].join("\n"),
      "utf8",
    );
    const failedSynth = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(failedSynth.status).toBe(1);
    expect(failedSynth.stderr).toContain("apps/server/src/services/rogue.ts");
    expect(failedSynth.stderr.trim().split(/\r?\n/)).toHaveLength(13);

    const realCheck = spawnSync(process.execPath, [lintScript, "--root", appRoot], {
      encoding: "utf8",
    });
    expect(realCheck.status).toBe(0);
  });

  it("default af export delegates cleanly with CODEDEN_HOME and AGENT_FLOW_STATE_ROOT", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      '#!/bin/sh\nprintf \'{"ok":true,"env":"%s"}\n\' "$AGENT_FLOW_STATE_ROOT"\n',
    );
    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const prevHome = process.env.CODEDEN_HOME;
    const prevState = process.env.AGENT_FLOW_STATE_ROOT;
    process.env.CODEDEN_HOME = homeDir;
    process.env.AGENT_FLOW_STATE_ROOT = stateRoot;
    try {
      const result = await af({ argv: ["status", "--board"], cwd: root, kind: "read" });
      expect(result.code).toBe(0);
      expect(JSON.parse(result.stdout)).toEqual({ ok: true, env: stateRoot });
      expect(readCallsLog(homeDir)).toHaveLength(1);
    } finally {
      if (prevHome === undefined) delete process.env.CODEDEN_HOME;
      else process.env.CODEDEN_HOME = prevHome;
      if (prevState === undefined) delete process.env.AGENT_FLOW_STATE_ROOT;
      else process.env.AGENT_FLOW_STATE_ROOT = prevState;
    }
  });

  it("UD2 zero credential file reads and zero auth probes during tools lock and af invocation", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const claudeDir = join(homeDir, ".claude");
    const codexDir = join(homeDir, ".codex");
    mkdirSync(claudeDir, { recursive: true });
    mkdirSync(codexDir, { recursive: true });

    const secretFiles = [
      join(homeDir, ".claude.json"),
      join(claudeDir, "credentials.json"),
      join(codexDir, "auth.json"),
      join(homeDir, "auth.json"),
    ];
    const beforeTimes = new Map<string, number>();
    for (const file of secretFiles) {
      writeFileSync(file, '{"token":"do-not-read"}', "utf8");
      beforeTimes.set(file, statSync(file).atimeMs);
      chmodSync(file, 0o000);
      lockedPermissions.push(file);
    }

    const probeMarker = join(root, "auth-probe-called");
    const binDir = join(root, "bin");
    writeExecutable(
      join(binDir, "claude"),
      `#!/bin/sh
echo "probed" > "${probeMarker}"
exit 1
`,
    );
    writeExecutable(
      join(binDir, "codex"),
      `#!/bin/sh
echo "probed" > "${probeMarker}"
exit 1
`,
    );

    const lockedAf = writeExecutable(join(binDir, "af"), '#!/bin/sh\necho "{}"\nexit 0\n');
    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: {
        HOME: homeDir,
        PATH: `${binDir}:/usr/bin:/bin`,
        AGENT_FLOW_STATE_ROOT: stateRoot,
      },
      platform: "darwin",
    });

    const lock = readToolsLock(stateRoot, { platform: "darwin" });
    expect(lock.af.path).toBe(lockedAf);
    const res = await invoker.af({ argv: ["status", "--board"], cwd: root, kind: "read" });
    expect(res.code).toBe(0);
    expect(existsSync(probeMarker)).toBe(false);

    for (const file of secretFiles) {
      chmodSync(file, 0o600);
      expect(statSync(file).atimeMs).toBe(beforeTimes.get(file));
    }

    const toolsSrc = readFileSync(
      resolve(dirname(fileURLToPath(import.meta.url)), "../../src/af/tools.ts"),
      "utf8",
    );
    const invokeSrc = readFileSync(
      resolve(dirname(fileURLToPath(import.meta.url)), "../../src/af/invoke.ts"),
      "utf8",
    );
    for (const src of [toolsSrc, invokeSrc]) {
      expect(src).not.toMatch(/\.claude|\.codex|auth\.json|auth status|login status/);
    }
  });

  it("resolveStateRoot kills hung login shell trapping SIGTERM and parses pretty-printed JSON", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    mkdirSync(homeDir, { recursive: true });
    const pidFile = join(root, "hung-shell.pid");

    const hungShell = writeExecutable(
      join(root, "hung-shell"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
fs.writeFileSync(${JSON.stringify(pidFile)}, String(process.pid));
process.on("SIGTERM", () => {});
setInterval(() => {}, 1000);
`,
    );
    spawnSync(hungShell, ["--probe"]);
    markLoginShellPathApplied();

    const hungInvoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: hungShell },
      platform: "darwin",
      stateRootTimeoutMs: 250,
      killGraceMs: 200,
    });

    await expect(hungInvoker.resolveStateRoot()).rejects.toMatchObject({
      code: "state_root_resolution_failed",
    });

    const hungPid = Number(readFileSync(pidFile, "utf8").trim());
    await new Promise((r) => setTimeout(r, 400));
    let stillAlive = true;
    try {
      process.kill(hungPid, 0);
    } catch {
      stillAlive = false;
    }
    expect(stillAlive).toBe(false);

    const expectedRoot = join(root, "pretty-state-root");
    const prettyShell = writeExecutable(
      join(root, "pretty-shell"),
      `#!/bin/sh
echo "rc noise"
eval "$4"
`,
    );
    const prettyAf = writeExecutable(
      join(root, "pretty-bin", "af"),
      `#!/bin/sh
printf '{\n  "resolved": "%s",\n  "source": "xdg"\n}\n' "${expectedRoot}"
`,
    );
    const prettyInvoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: prettyShell },
      bootstrapAfPath: prettyAf,
      platform: "darwin",
    });
    expect(await prettyInvoker.resolveStateRoot()).toBe(expectedRoot);
  });

  it("handles sync spawn error cleanly, supports AbortSignal and long read timeoutMs, cleans orphan pipes, and allows empty optional providers", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    mkdirSync(homeDir, { recursive: true });
    mkdirSync(stateRoot, { recursive: true });

    const termMarker = join(root, "abort-term");
    const orphanPidFile = join(root, "orphan.pid");
    const markerBeforeSpawn = join(root, "preabort-ran");

    const slowAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
const cp = require("node:child_process");
if (process.argv.includes("--orphan-pipe")) {
  const bg = cp.spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
    stdio: ["ignore", 1, 2],
  });
  fs.writeFileSync(${JSON.stringify(orphanPidFile)}, String(bg.pid));
  process.on("SIGTERM", () => {});
  setInterval(() => {}, 1000);
} else if (process.argv.includes("--preaborted")) {
  fs.writeFileSync(${JSON.stringify(markerBeforeSpawn)}, "ran");
} else {
  process.on("SIGTERM", () => {
    fs.writeFileSync(${JSON.stringify(termMarker)}, "term");
  });
  setInterval(() => {}, 1000);
}
`,
    );
    spawnSync(slowAf, ["--probe"]);

    writeFileSync(
      join(stateRoot, "tools.lock.json"),
      JSON.stringify({
        schema: 1,
        af: { path: slowAf },
        providers: { claude: { path: "" }, codex: {}, cursor: null },
      }),
      "utf8",
    );
    markLoginShellPathApplied();

    const parsedLock = readToolsLock(stateRoot, { platform: "darwin" });
    expect(parsedLock.af.path).toBe(slowAf);

    expect(
      defaultTimeoutMs({
        kind: "read",
        argv: ["status", "--all", "--watch", "--events"],
        timeoutMs: 3_700_000,
      }),
    ).toBe(3_700_000);
    for (const bad of [0, -5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(() =>
        defaultTimeoutMs({ kind: "read", argv: ["status"], timeoutMs: bad }),
      ).toThrowError(AfToolsError);
    }

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
      killGraceMs: 200,
    });

    const syncErrResult = await invoker.af({
      argv: ["bad\0arg"],
      cwd: root,
      kind: "read",
    });
    expect(syncErrResult.code).toBe(1);
    expect(syncErrResult.timedOut).toBe(false);
    expect(syncErrResult.stderr.length).toBeGreaterThan(0);

    const preAborted = new AbortController();
    preAborted.abort();
    const preAbortedRes = await invoker.af({
      argv: ["--preaborted"],
      cwd: root,
      kind: "read",
      signal: preAborted.signal,
    });
    expect(preAbortedRes.timedOut).toBe(false);
    expect(preAbortedRes.code).not.toBe(0);
    expect(existsSync(markerBeforeSpawn)).toBe(false);

    const ac = new AbortController();
    setTimeout(() => ac.abort(), 150);
    const abortedRes = await invoker.af({
      argv: ["status", "--all", "--watch", "--events"],
      cwd: root,
      kind: "read",
      timeoutMs: 3_700_000,
      signal: ac.signal,
    });
    expect(abortedRes.timedOut).toBe(false);
    expect(abortedRes.code).not.toBe(0);
    expect(existsSync(termMarker)).toBe(true);

    try {
      const orphanStarted = Date.now();
      const orphanRes = await invoker.af({
        argv: ["--orphan-pipe"],
        cwd: root,
        kind: "read",
        timeoutMs: 250,
      });
      const orphanElapsed = Date.now() - orphanStarted;
      expect(orphanRes.timedOut).toBe(true);
      expect(orphanElapsed).toBeLessThan(2_000);
    } finally {
      if (existsSync(orphanPidFile)) {
        const bgPid = Number(readFileSync(orphanPidFile, "utf8").trim());
        try {
          process.kill(bgPid, "SIGKILL");
        } catch {}
      }
    }
  });
});
