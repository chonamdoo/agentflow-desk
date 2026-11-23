import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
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
  checkAfStartup,
  createAfInvoker,
  defaultTimeoutMs,
  resetDefaultAfInvoker,
  scopeExecArgv,
  setDefaultAfHome,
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
printf '{"ok":true,"state_root":"%s","host_sentinel":"%s"}\n' "$AGENT_FLOW_STATE_ROOT" "\${AF_HOST_LEAK_SENTINEL:-unset}"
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

    const prevSentinel = process.env.AF_HOST_LEAK_SENTINEL;
    process.env.AF_HOST_LEAK_SENTINEL = "host-secret-value";
    try {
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
      expect(JSON.parse(first.stdout)).toEqual({
        ok: true,
        state_root: expectedStateRoot,
        host_sentinel: "unset",
      });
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
      expect(JSON.parse(third.stdout)).toEqual({
        ok: true,
        state_root: overrideStateRoot,
        host_sentinel: "unset",
      });
      expect(readFileSync(stateRootCallsLog, "utf8").trim().split(/\r?\n/)).toHaveLength(1);
    } finally {
      if (prevSentinel === undefined) delete process.env.AF_HOST_LEAK_SENTINEL;
      else process.env.AF_HOST_LEAK_SENTINEL = prevSentinel;
    }
  });

  it("write deadline sends SIGTERM then SIGKILL after 2s and writes no tombstone", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const termMarker = join(root, "got-sigterm");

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
    expect(defaultTimeoutMs({ kind: "write", argv: ["hold", "--", "--global"] })).toBe(60_000);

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
    expect(result.code).toBe(137);
    expect(existsSync(termMarker)).toBe(true);
    expect(elapsedMs).toBeGreaterThanOrEqual(2_300);
    expect(elapsedMs).toBeLessThan(8_000);

    const calls = readCallsLog(homeDir);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv).toEqual(["pause", "--run", "run-1"]);
    expect(calls[0]?.code).toBe(137);
    expect(readdirSync(stateRoot)).toEqual(["tools.lock.json"]);
    expect(readdirSync(homeDir)).toEqual(["af-calls.jsonl"]);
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

  it("preserves the start argv for execution and redacts a structured secret refusal in the log", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const argvPath = join(root, "received-argv");
    const rejected = ["start", "--title", "fixture secret report", "fixture credential input"];
    const accepted = ["start", "--title", "Example", "A normal task"];
    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
printf '%s\\n' "$@" > "${argvPath}"
if [ "$3" = "fixture secret report" ]; then
  echo '{"refused":"secret_shaped","message":"input is secret-shaped"}'
  exit 2
fi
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
    const start = (argv: string[]) => invoker.af({ argv, cwd: root, kind: "write", human: true });

    expect((await start(rejected)).code).toBe(2);
    expect(readFileSync(argvPath, "utf8").trimEnd().split("\n")).toEqual(rejected);
    expect((await start(accepted)).code).toBe(0);
    expect(readFileSync(argvPath, "utf8").trimEnd().split("\n")).toEqual(accepted);
    expect(readCallsLog(homeDir)).toEqual([
      { seq: 1, kind: "write", argv: ["start", "[redacted]"], exe: lockedAf, code: 2, human: true },
      { seq: 2, kind: "write", argv: accepted, exe: lockedAf, code: 0, human: true },
    ]);
  });

  it("streams exact UTF-8 stdin without recording it in the call log", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const lockedAf = writeExecutable(join(root, "bin", "af"), "#!/bin/sh\nexec /bin/cat\n");
    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();
    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    const argv = ["decision", "answer", "--text-stdin"];
    const stdin = "  --text\n한글 답변  \n";
    expect(await invoker.af({ argv, cwd: root, kind: "write", stdin })).toEqual({
      code: 0,
      stdout: stdin,
      stderr: "",
      timedOut: false,
    });
    expect(readCallsLog(homeDir)).toEqual([
      { seq: 1, kind: "write", argv, exe: lockedAf, code: 0, human: false },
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
    const barrierFile = join(root, "requested-seen.barrier");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
process.stdout.write('{"requested":"req-1","origin":"card:c1","run":"run-1"}\\n');
let ticks = 0;
const timer = setInterval(() => {
  ticks += 1;
  if (fs.existsSync(${JSON.stringify(barrierFile)})) {
    clearInterval(timer);
    process.stdout.write('{"run":"run-1","started":true}\\n');
    process.exit(0);
  }
  if (ticks > 300) {
    clearInterval(timer);
    process.exit(42);
  }
}, 10);
`,
    );
    spawnSync(lockedAf, ["--probe"]);

    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    const seenLines: string[] = [];
    let promiseSettled = false;
    let sawRequestedWhilePending = false;

    const callPromise = invoker.af({
      argv: ["start", "--request-id", "req-1", "--origin", "card:c1", "fix bug"],
      cwd: root,
      kind: "write",
      human: true,
      onLine: (line) => {
        seenLines.push(line);
        if (line.includes('"requested"')) {
          expect(promiseSettled).toBe(false);
          sawRequestedWhilePending = true;
          writeFileSync(barrierFile, "ok", "utf8");
        }
      },
    });
    void callPromise.finally(() => {
      promiseSettled = true;
    });

    const result = await callPromise;

    expect(result.code).toBe(0);
    expect(sawRequestedWhilePending).toBe(true);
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
    const serverEntrypoints = [
      "apps/server/src/dev.ts",
      "apps/desktop/src/server/serve.ts",
      "apps/cli/src/commands.ts",
    ];
    for (const rel of serverEntrypoints) {
      const src = readFileSync(join(appRoot, rel), "utf8");
      const applyMatch = /\bapplyLoginShellPath\s*\(/.exec(src);
      const markMatch = /\bmarkLoginShellPathApplied\s*\(/.exec(src);
      const setHomeMatch = /\bsetDefaultAfHome\s*\(/.exec(src);
      const startMatch = /\bstartServer\s*\(/.exec(src);
      expect(applyMatch).not.toBeNull();
      expect(markMatch).not.toBeNull();
      expect(setHomeMatch).not.toBeNull();
      expect(startMatch).not.toBeNull();
      expect(markMatch?.index ?? -1).toBeGreaterThan(applyMatch?.index ?? -1);
      expect(setHomeMatch?.index ?? -1).toBeGreaterThan(markMatch?.index ?? -1);
      expect(startMatch?.index ?? -1).toBeGreaterThan(setHomeMatch?.index ?? -1);
    }

    const runnerSrc = readFileSync(join(appRoot, "apps/runner/src/main.ts"), "utf8");
    const runnerApply = /\bapplyLoginShellPath\s*\(/.exec(runnerSrc);
    const runnerStart = /\bstartRunner\s*\(/.exec(runnerSrc);
    expect(runnerApply).not.toBeNull();
    expect(runnerStart).not.toBeNull();
    expect(runnerStart?.index ?? -1).toBeGreaterThan(runnerApply?.index ?? -1);
  });

  it("no-af-outside-invoker rejects af/afx spawns outside invoke.ts including scope.ts, cjs/js, and tainted lock vars", () => {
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
        'join(stateRoot, "af");',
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

    const scopeFile = join(synthRoot, "packages/providers/src/util/scope.ts");
    writeFileSync(
      scopeFile,
      'import { spawn } from "node:child_process";\nspawn("af", ["scope", "exec"]);\n',
      "utf8",
    );
    const scopeCheck = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(scopeCheck.status).toBe(1);
    expect(scopeCheck.stderr).toContain("packages/providers/src/util/scope.ts");
    rmSync(scopeFile);

    const cjsFile = join(synthRoot, "apps/server/src/services/rogue.cjs");
    writeFileSync(
      cjsFile,
      'const { spawn } = require("node:child_process");\nspawn("af", ["status"]);\n',
      "utf8",
    );
    const cjsCheck = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(cjsCheck.status).toBe(1);
    expect(cjsCheck.stderr).toContain("apps/server/src/services/rogue.cjs");
    rmSync(cjsFile);

    const taintedFile = join(synthRoot, "apps/server/src/services/tainted.ts");
    writeFileSync(
      taintedFile,
      [
        'import { spawn } from "node:child_process";',
        "declare function resolveLockedAfPath(stateRoot: string): string;",
        "declare const stateRoot: string;",
        "const afExe = resolveLockedAfPath(stateRoot);",
        'spawn(afExe, ["abort"]);',
      ].join("\n"),
      "utf8",
    );
    const taintedCheck = spawnSync(process.execPath, [lintScript, "--root", synthRoot], {
      encoding: "utf8",
    });
    expect(taintedCheck.status).toBe(1);
    expect(taintedCheck.stderr).toContain("apps/server/src/services/tainted.ts");
    rmSync(taintedFile);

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
  process.stdout.write("ready\\n");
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
    const abortedRes = await invoker.af({
      argv: ["status", "--all", "--watch", "--events"],
      cwd: root,
      kind: "read",
      timeoutMs: 3_700_000,
      signal: ac.signal,
      onLine: (line) => {
        if (line === "ready") ac.abort();
      },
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

  it("bounds streaming stdout/stderr with onLine and enforces 32-bit timeoutMs upper limit", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");

    expect(defaultTimeoutMs({ kind: "read", argv: ["status"], timeoutMs: 2_147_483_647 })).toBe(
      2_147_483_647,
    );
    for (const bad of [2_147_483_648, 1.5]) {
      expect(() =>
        defaultTimeoutMs({ kind: "read", argv: ["status"], timeoutMs: bad }),
      ).toThrowError(AfToolsError);
    }

    const noisyAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
for (let i = 0; i < 40; i += 1) {
  process.stdout.write("line-" + String(i).padStart(2, "0") + "-" + "x".repeat(72) + "\\n");
}
for (let i = 0; i < 20; i += 1) {
  process.stderr.write("err-" + String(i).padStart(2, "0") + "-" + "y".repeat(60) + "\\n");
}
`,
    );
    spawnSync(noisyAf, ["--probe"]);
    writeToolsLock(stateRoot, noisyAf);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
      maxStreamingOutputBytes: 512,
    });

    const streamedLines: string[] = [];
    const result = await invoker.af({
      argv: ["start", "--origin", "card:1"],
      cwd: root,
      kind: "write",
      onLine: (line) => streamedLines.push(line),
    });

    expect(result.code).toBe(0);
    expect(streamedLines).toHaveLength(40);
    expect(result.stdout.length).toBeLessThanOrEqual(512);
    expect(result.stderr.length).toBeLessThanOrEqual(512);
  });

  it("handles pre-abort and in-flight abort during state-root resolution without poisoning shared cache", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    mkdirSync(homeDir, { recursive: true });
    const shellCountFile = join(root, "shell-spawns.log");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
if (process.argv[2] === "state-root") {
  process.stdout.write(JSON.stringify({ resolved: ${JSON.stringify(stateRoot)}, source: "xdg" }) + "\\n");
  process.exit(0);
}
process.stdout.write('{"ok":true}\\n');
`,
    );
    spawnSync(lockedAf, ["--probe"]);
    writeToolsLock(stateRoot, lockedAf);

    const slowShell = writeExecutable(
      join(root, "slow-shell"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
const cp = require("node:child_process");
fs.appendFileSync(${JSON.stringify(shellCountFile)}, "spawn\\n");
const cmd = process.argv[process.argv.length - 1];
setTimeout(() => {
  cp.execFileSync("/bin/sh", ["-c", cmd], { stdio: "inherit" });
  process.exit(0);
}, 150);
`,
    );
    spawnSync(slowShell, ["--probe"]);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: slowShell },
      bootstrapAfPath: lockedAf,
      platform: "darwin",
    });

    const preAborted = new AbortController();
    preAborted.abort();
    const preAbortedRes = await invoker.af({
      argv: ["status"],
      cwd: root,
      kind: "read",
      signal: preAborted.signal,
    });
    expect(preAbortedRes.timedOut).toBe(false);
    expect(preAbortedRes.code).not.toBe(0);
    expect(existsSync(shellCountFile)).toBe(false);

    const raceAborted = new AbortController();
    setTimeout(() => raceAborted.abort(), 30);

    const settledAt: Record<string, number> = {};
    const [abortedRes, liveRes] = await Promise.all([
      invoker
        .af({
          argv: ["status"],
          cwd: root,
          kind: "read",
          signal: raceAborted.signal,
        })
        .then((res) => {
          settledAt.aborted = performance.now();
          return res;
        }),
      invoker
        .af({
          argv: ["status"],
          cwd: root,
          kind: "read",
        })
        .then((res) => {
          settledAt.live = performance.now();
          return res;
        }),
    ]);

    expect(abortedRes.timedOut).toBe(false);
    expect(abortedRes.code).not.toBe(0);
    expect(settledAt.aborted).toBeLessThan((settledAt.live ?? 0) - 40);
    expect(liveRes.timedOut).toBe(false);
    expect(liveRes.code).toBe(0);
    expect(JSON.parse(liveRes.stdout)).toEqual({ ok: true });
    expect(readFileSync(shellCountFile, "utf8").trim().split(/\r?\n/)).toHaveLength(1);
    expect(readCallsLog(homeDir)).toHaveLength(1);
  });

  it("settles fast normal exit with pipe-holding grandchild as non-timeout and cleans up slow post-marker login shell", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    mkdirSync(homeDir, { recursive: true });
    const grandchildPidFile = join(root, "grandchild.pid");
    const slowShellPidFile = join(root, "slow-shell.pid");

    const fastExitWithGrandchildAf = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
const cp = require("node:child_process");
if (process.argv[2] === "state-root") {
  process.stdout.write(JSON.stringify({ resolved: ${JSON.stringify(stateRoot)}, source: "xdg" }) + "\\n");
  process.exit(0);
}
const bg = cp.spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
  stdio: ["ignore", 1, 2],
  detached: true,
});
fs.writeFileSync(${JSON.stringify(grandchildPidFile)}, String(bg.pid));
bg.unref();
process.stdout.write('{"ok":true}\\n');
process.exit(0);
`,
    );
    spawnSync(fastExitWithGrandchildAf, ["--probe"]);
    writeToolsLock(stateRoot, fastExitWithGrandchildAf);
    markLoginShellPathApplied();

    const fastInvoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
      killGraceMs: 150,
    });

    try {
      const started = Date.now();
      const res = await fastInvoker.af({
        argv: ["status", "--board"],
        cwd: root,
        kind: "read",
        timeoutMs: 5_000,
      });
      const elapsed = Date.now() - started;

      expect(res.code).toBe(0);
      expect(res.timedOut).toBe(false);
      expect(JSON.parse(res.stdout)).toEqual({ ok: true });
      expect(elapsed).toBeLessThan(1_000);
    } finally {
      if (existsSync(grandchildPidFile)) {
        const bgPid = Number(readFileSync(grandchildPidFile, "utf8").trim());
        try {
          process.kill(bgPid, "SIGKILL");
        } catch {}
      }
    }

    const postMarkerHungShell = writeExecutable(
      join(root, "post-marker-hung-shell"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
const cp = require("node:child_process");
fs.writeFileSync(${JSON.stringify(slowShellPidFile)}, String(process.pid));
process.on("SIGTERM", () => {});
const cmd = process.argv[process.argv.length - 1];
cp.execFileSync("/bin/sh", ["-c", cmd], { stdio: "inherit" });
setInterval(() => {}, 1000);
`,
    );
    spawnSync(postMarkerHungShell, ["--probe"]);

    const shellInvoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: postMarkerHungShell },
      bootstrapAfPath: fastExitWithGrandchildAf,
      platform: "darwin",
      killGraceMs: 150,
      stateRootTimeoutMs: 3_000,
    });

    try {
      const started = Date.now();
      const resolved = await shellInvoker.resolveStateRoot();
      const elapsed = Date.now() - started;
      expect(resolved).toBe(stateRoot);
      expect(elapsed).toBeLessThan(1_000);

      const shellPid = Number(readFileSync(slowShellPidFile, "utf8").trim());
      await new Promise((r) => setTimeout(r, 450));
      let alive = true;
      try {
        process.kill(shellPid, 0);
      } catch {
        alive = false;
      }
      expect(alive).toBe(false);
    } finally {
      if (existsSync(slowShellPidFile)) {
        const shellPid = Number(readFileSync(slowShellPidFile, "utf8").trim());
        try {
          process.kill(shellPid, "SIGKILL");
        } catch {}
      }
    }
  });

  it("validates state root, enforces failure retry cooldown, and reports checkAfStartup", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    mkdirSync(homeDir, { recursive: true });
    markLoginShellPathApplied();

    const relInvoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: "relative/state" },
      platform: "darwin",
    });
    await expect(relInvoker.resolveStateRoot()).rejects.toMatchObject({
      code: "state_root_resolution_failed",
    });

    const attemptsLog = join(root, "state-root-attempts.log");
    const recoveryShell = writeExecutable(
      join(root, "flaky-shell"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
fs.appendFileSync(${JSON.stringify(attemptsLog)}, "try\\n");
const count = fs.readFileSync(${JSON.stringify(attemptsLog)}, "utf8").trim().split(/\\r?\\n/).length;
if (count === 1) {
  process.stderr.write("temporary failure\\n");
  process.exit(1);
}
const cp = require("node:child_process");
cp.execFileSync("/bin/sh", ["-c", process.argv[process.argv.length - 1]], { stdio: "inherit" });
`,
    );
    spawnSync(recoveryShell, ["--probe"]);

    const okAf = writeExecutable(
      join(root, "bin", "af"),
      `#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{"resolved":"%s","source":"xdg"}\\n' "${stateRoot}"
  exit 0
fi
exit 0
`,
    );

    const cooldownInvoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: recoveryShell },
      bootstrapAfPath: okAf,
      platform: "darwin",
      stateRootRetryCooldownMs: 60,
    });

    await expect(cooldownInvoker.resolveStateRoot()).rejects.toMatchObject({
      code: "state_root_resolution_failed",
    });
    await expect(cooldownInvoker.resolveStateRoot()).rejects.toMatchObject({
      code: "state_root_resolution_failed",
    });
    expect(readFileSync(attemptsLog, "utf8").trim().split(/\r?\n/)).toHaveLength(1);

    await new Promise((r) => setTimeout(r, 90));
    expect(await cooldownInvoker.resolveStateRoot()).toBe(stateRoot);
    expect(readFileSync(attemptsLog, "utf8").trim().split(/\r?\n/)).toHaveLength(2);

    const badStartup = await checkAfStartup({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    expect(badStartup.ok).toBe(false);
    if (!badStartup.ok) {
      expect(badStartup.error).toBeInstanceOf(AfToolsError);
      expect(badStartup.error.message).toContain("af tools resolve");
    }

    writeToolsLock(stateRoot, okAf);
    const goodStartup = await checkAfStartup({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    expect(goodStartup).toMatchObject({
      ok: true,
      stateRoot,
      tools: {
        af: {
          path: okAf,
        },
      },
    });
  });

  it("shares monotonic seq across invokers, survives log write failure, honors setDefaultAfHome, and handles R3 tools errors", async () => {
    const root = createTempDir();
    const sharedHome = join(root, "shared-home");
    const customDefaultHome = join(root, "custom-default-home");
    const stateRoot = join(root, "state");
    const blockedHomeFile = join(root, "not-a-directory");
    writeFileSync(blockedHomeFile, "file", "utf8");

    const lockedAf = writeExecutable(
      join(root, "bin", "af"),
      "#!/bin/sh\necho '{\"ok\":true}'\nexit 0\n",
    );
    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const invA = createAfInvoker({
      home: sharedHome,
      env: { HOME: sharedHome, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    const invB = createAfInvoker({
      home: sharedHome,
      env: { HOME: sharedHome, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });

    await invA.af({ argv: ["status"], cwd: root, kind: "read" });
    await invB.af({ argv: ["doctor"], cwd: root, kind: "read" });
    expect(readCallsLog(sharedHome).map((entry) => entry.seq)).toEqual([1, 2]);

    const logErrors: unknown[] = [];
    const resilientInvoker = createAfInvoker({
      home: blockedHomeFile,
      env: { HOME: sharedHome, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
      onLogError: (err) => logErrors.push(err),
    });
    const resilientRes = await resilientInvoker.af({
      argv: ["status"],
      cwd: root,
      kind: "read",
    });
    expect(resilientRes.code).toBe(0);
    expect(JSON.parse(resilientRes.stdout)).toEqual({ ok: true });
    expect(logErrors).toHaveLength(1);

    const prevState = process.env.AGENT_FLOW_STATE_ROOT;
    process.env.AGENT_FLOW_STATE_ROOT = stateRoot;
    try {
      setDefaultAfHome(customDefaultHome);
      const defaultRes = await af({ argv: ["status"], cwd: root, kind: "read" });
      expect(defaultRes.code).toBe(0);
      expect(readCallsLog(customDefaultHome)).toHaveLength(1);
    } finally {
      if (prevState === undefined) delete process.env.AGENT_FLOW_STATE_ROOT;
      else process.env.AGENT_FLOW_STATE_ROOT = prevState;
    }

    expect(
      diagnoseAfExit({
        code: 78,
        stdout: "",
        stderr: "af: kit_too_old: upgrade needed even if kit_upgrade_blocked appears later\n",
      })?.code,
    ).toBe("kit_too_old");
    expect(
      diagnoseAfExit({
        code: 1,
        stdout: "",
        stderr: "af: kit_too_old: non-78 exit\n",
      }),
    ).toBeNull();

    expect(() =>
      parseProjectAddOutput({
        code: 0,
        stdout: "not-json",
        stderr: "",
      }),
    ).toThrowError(AfToolsError);
    let caught: unknown;
    try {
      parseProjectAddOutput({
        code: 0,
        stdout: JSON.stringify({ kit_id: 123 }),
        stderr: "",
      });
    } catch (error) {
      caught = error;
    }
    expect(caught).toBeInstanceOf(AfToolsError);
    expect((caught as AfToolsError).code).toBe("config_error");
  });

  it("commits seq only after a successful append and survives a throwing onLogError", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    mkdirSync(homeDir, { recursive: true });
    const lockedAf = writeExecutable(join(root, "bin", "af"), "#!/bin/sh\necho '{}'\nexit 0\n");
    writeToolsLock(stateRoot, lockedAf);
    markLoginShellPathApplied();

    const reported: unknown[] = [];
    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
      onLogError: (error) => {
        reported.push(error);
        throw new Error("onLogError exploded");
      },
    });

    await invoker.af({ argv: ["status"], cwd: root, kind: "read" });
    const logPath = join(homeDir, "af-calls.jsonl");
    lockedPermissions.push(logPath);
    chmodSync(logPath, 0o444);
    const failing = await invoker.af({ argv: ["doctor"], cwd: root, kind: "read" });
    expect(failing.code).toBe(0);
    expect(reported).toHaveLength(1);
    chmodSync(logPath, 0o644);

    await invoker.af({ argv: ["status", "--board"], cwd: root, kind: "read" });
    expect(readCallsLog(homeDir).map((entry) => entry.seq)).toEqual([1, 2]);
  });

  it("keeps draining stdout from a pipe-holding descendant that writes after the leader exits", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    const stateRoot = join(root, "state");
    const readyFile = join(root, "grandchild.ready");
    mkdirSync(homeDir, { recursive: true });

    const draining = writeExecutable(
      join(root, "bin", "af"),
      `#!${process.execPath}
if (process.argv.includes("--probe")) process.exit(0);
const fs = require("node:fs");
const cp = require("node:child_process");
const script = [
  "const fs = require('node:fs');",
  "fs.writeFileSync(" + JSON.stringify(${JSON.stringify(readyFile)}) + ", 'ready');",
  "let i = 0;",
  "const t = setInterval(() => {",
  "  i += 1;",
  "  process.stdout.write('c' + i + '\\\\n');",
  "  if (i === 3) { clearInterval(t); }",
  "}, 30);",
].join("\\n");
cp.spawn(process.execPath, ["-e", script], { stdio: ["ignore", 1, 2], detached: true }).unref();
const poll = setInterval(() => {
  if (fs.existsSync(${JSON.stringify(readyFile)})) {
    clearInterval(poll);
    process.exit(0);
  }
}, 2);
`,
    );
    spawnSync(draining, ["--probe"]);
    writeToolsLock(stateRoot, draining);
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      env: { HOME: homeDir, AGENT_FLOW_STATE_ROOT: stateRoot },
      platform: "darwin",
    });
    const res = await invoker.af({ argv: ["status"], cwd: root, kind: "read" });

    expect(res.code).toBe(0);
    expect(res.timedOut).toBe(false);
    expect(res.stdout).toContain("c1");
    expect(res.stdout).toContain("c2");
    expect(res.stdout).toContain("c3");
  });

  it("login shell deadline still SIGKILLs SIGTERM-ignoring descendants after the leader exits", async () => {
    const root = createTempDir();
    const homeDir = join(root, "home");
    mkdirSync(homeDir, { recursive: true });
    const pidFile = join(root, "descendant.pid");

    const shell = writeExecutable(
      join(root, "group-shell"),
      `#!/bin/sh
trap '' TERM
sh -c 'echo $$ > "${pidFile}"; exec sleep 30' &
trap - TERM
sleep 30
`,
    );
    markLoginShellPathApplied();

    const invoker = createAfInvoker({
      home: homeDir,
      userHome: homeDir,
      env: { HOME: homeDir, SHELL: shell },
      platform: "darwin",
      stateRootTimeoutMs: 400,
      killGraceMs: 200,
    });

    try {
      await expect(invoker.resolveStateRoot()).rejects.toMatchObject({
        code: "state_root_resolution_failed",
      });
      expect(existsSync(pidFile)).toBe(true);
      const descendantPid = Number(readFileSync(pidFile, "utf8").trim());
      await new Promise((r) => setTimeout(r, 800));
      let alive = true;
      try {
        process.kill(descendantPid, 0);
      } catch {
        alive = false;
      }
      expect(alive).toBe(false);
    } finally {
      if (existsSync(pidFile)) {
        try {
          process.kill(Number(readFileSync(pidFile, "utf8").trim()), "SIGKILL");
        } catch {}
      }
    }
  });

  it("boundary lint narrows lock taint and catches multiline, destructured, reassigned, inline-module and escaped-quote af spawns", () => {
    const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
    const lintScript = join(appRoot, "scripts/lint-af-boundaries.mjs");
    const synthRoot = createTempDir("afdesk-lint-r4-");
    const srcDir = join(synthRoot, "apps/server/src/services");
    mkdirSync(srcDir, { recursive: true });
    const runLint = () =>
      spawnSync(process.execPath, [lintScript, "--root", synthRoot], { encoding: "utf8" });

    writeFileSync(
      join(srcDir, "provider-clean.ts"),
      [
        'import { spawn } from "node:child_process";',
        "declare function readToolsLock(stateRoot: string): {",
        "  providers: { claude: { path: string } };",
        "  af: { path: string };",
        "};",
        "declare const stateRoot: string;",
        "const lock = readToolsLock(stateRoot);",
        'const lockFileName = "tools.lock.json";',
        'spawn(lock.providers.claude.path, ["--version"]);',
        'spawn("cat", [lockFileName]);',
        'function runProvider(cwd = "/tmp", s: string, claudeBin: string) {',
        "  const info = readToolsLock(s).af.path;",
        '  if (!info) throw new Error("no af");',
        '  spawn(claudeBin, ["--version"], { cwd });',
        "}",
      ].join("\n"),
      "utf8",
    );
    const clean = runLint();
    expect(clean.status).toBe(0);

    const bad: Record<string, string> = {
      "arrow-fn.ts": [
        'import { spawn } from "node:child_process";',
        "declare function resolveLockedAfPath(s: string): string;",
        "const run = (s: string) => {",
        "  const exe = resolveLockedAfPath(s);",
        '  spawn(exe, ["abort"]);',
        "};",
      ].join("\n"),
      "comma-decl.ts": [
        'import { spawn } from "node:child_process";',
        "declare function resolveLockedAfPath(s: string): string;",
        "declare const s: string;",
        "let a = 1, exe = resolveLockedAfPath(s);",
        'spawn(exe, ["abort"]);',
      ].join("\n"),
      "reordered-destructure.ts": [
        'import { spawn } from "node:child_process";',
        "declare function readToolsLock(s: string): { af: { sha256: string; path: string }; providers: unknown };",
        "declare const s: string;",
        "const { providers, af: { sha256, path: bin } } = readToolsLock(s);",
        'spawn(bin, ["abort"]);',
      ].join("\n"),
      "multiline.ts": [
        'import { spawn } from "node:child_process";',
        "declare function resolveLockedAfPath(s: string): string;",
        "declare const stateRoot: string;",
        "const exe =",
        "  resolveLockedAfPath(stateRoot);",
        'spawn(exe, ["abort"]);',
      ].join("\n"),
      "destructured.ts": [
        'import { spawn } from "node:child_process";',
        "declare function readToolsLock(s: string): { af: { path: string } };",
        "declare const stateRoot: string;",
        "const { af: { path: lockedBin } } = readToolsLock(stateRoot);",
        'spawn(lockedBin, ["abort"]);',
      ].join("\n"),
      "reassigned.ts": [
        'import { spawn } from "node:child_process";',
        "declare function resolveLockedAfPath(s: string): string;",
        "declare const stateRoot: string;",
        "let other: string;",
        "other = resolveLockedAfPath(stateRoot);",
        "spawn(other, []);",
      ].join("\n"),
      "inline-require.ts": 'require("node:child_process").spawn("af", ["abort"]);\n',
      "inline-import.ts":
        '(await import("node:child_process")).spawn("af", ["abort"]);\nexport {};\n',
      "escaped-quotes.ts": [
        'import { spawn } from "node:child_process";',
        'spawn("sh", ["-c", "sh -c \\"af abort\\""]);',
      ].join("\n"),
    };
    for (const [name, body] of Object.entries(bad)) {
      writeFileSync(join(srcDir, name), body, "utf8");
    }
    const failed = runLint();
    expect(failed.status).toBe(1);
    const lines = failed.stderr.trim().split(/\r?\n/);
    expect(lines).toHaveLength(Object.keys(bad).length);
    for (const name of Object.keys(bad)) {
      expect(failed.stderr).toContain(`apps/server/src/services/${name}`);
    }
    expect(failed.stderr).not.toContain("provider-clean.ts");
  });
});
