import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { executableOptions } from "../src/claude/options";
import { spawnResolved } from "../src/util/exec";
import {
  type AfScope,
  readScopeStatus,
  shellQuote,
  wrapCommand,
  wrapperScript,
} from "../src/util/scope";

describe("AfScope contract and worker wrapping", () => {
  let testDir: string;

  beforeEach(() => {
    testDir = join(tmpdir(), `af-scope-test-${Date.now()}-${Math.random().toString(36).slice(2)}`);
    mkdirSync(testDir, { recursive: true });
  });

  afterEach(() => {
    rmSync(testDir, { recursive: true, force: true });
  });

  it("wrapCommand builds af scope exec command with exact arguments", () => {
    const scope: AfScope = {
      run: "01934e6f-7b2a-7c91-8e34-112233445566",
      task: "t1",
      attempt: 1,
      statusFile: join(testDir, "status.json"),
    };
    const wrapped = wrapCommand(scope, "codex", ["app-server"]);
    expect(wrapped.command).toBe("af");
    expect(wrapped.args).toEqual([
      "scope",
      "exec",
      "--run",
      "01934e6f-7b2a-7c91-8e34-112233445566",
      "--role",
      "worker",
      "--task",
      "t1",
      "--attempt",
      "1",
      "--status-file",
      join(testDir, "status.json"),
      "--",
      "codex",
      "app-server",
    ]);
  });

  it("wrapCommand omits --task when empty or undefined", () => {
    const scope: AfScope = {
      run: "run-no-task",
      attempt: 0,
      statusFile: join(testDir, "status.json"),
    };
    const wrapped = wrapCommand(scope, "codex", ["app-server"]);
    expect(wrapped.args).toEqual([
      "scope",
      "exec",
      "--run",
      "run-no-task",
      "--role",
      "worker",
      "--attempt",
      "0",
      "--status-file",
      join(testDir, "status.json"),
      "--",
      "codex",
      "app-server",
    ]);
  });

  it("wrapCommand respects custom afPath", () => {
    const scope: AfScope = {
      run: "run-custom",
      task: "task-custom",
      attempt: 2,
      statusFile: join(testDir, "status.json"),
    };
    const wrapped = wrapCommand(scope, "/usr/bin/claude", ["--version"], "/custom/bin/af");
    expect(wrapped.command).toBe("/custom/bin/af");
    expect(wrapped.args[0]).toBe("scope");
    expect(wrapped.args[1]).toBe("exec");
    expect(wrapped.args).toContain("/usr/bin/claude");
  });

  it("wrapperScript generates POSIX shell script with single-quote escaping for native binary", () => {
    const scope: AfScope = {
      run: "run-1",
      task: "t1",
      attempt: 1,
      statusFile: join(testDir, "status.json"),
    };
    const script = wrapperScript(scope, "/usr/local/bin/claude");
    expect(script.startsWith("#!/bin/sh\n")).toBe(true);
    expect(script).toContain(
      "exec 'af' 'scope' 'exec' '--run' 'run-1' '--role' 'worker' '--task' 't1' '--attempt' '1'",
    );
    expect(script).toContain(`'--status-file' '${join(testDir, "status.json")}'`);
    expect(script).toContain("'/usr/local/bin/claude' \"$@\"");
  });

  it("wrapperScript handles npm-installed node scripts", () => {
    const scope: AfScope = {
      run: "run-2",
      task: "t2",
      attempt: 3,
      statusFile: join(testDir, "status.json"),
    };
    const script = wrapperScript(
      scope,
      "/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js",
    );
    expect(script).toContain(
      "node '/usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js' \"$@\"",
    );
  });

  it("shellQuote escapes single quotes correctly", () => {
    expect(shellQuote("simple")).toBe("'simple'");
    expect(shellQuote("with'quote")).toBe("'with'\\''quote'");
  });

  it("readScopeStatus parses admitted and refused status files", () => {
    const admittedFile = join(testDir, "admitted.json");
    writeFileSync(
      admittedFile,
      JSON.stringify({ scope: "admitted", run: "run-1", leaf: "worker-1" }),
    );
    const admittedAt = 1_700_000_000_000;
    utimesSync(admittedFile, admittedAt / 1_000, admittedAt / 1_000);
    expect(readScopeStatus(admittedFile)).toEqual({ scope: "admitted", admittedAt });

    const refusedFile = join(testDir, "refused.json");
    writeFileSync(refusedFile, JSON.stringify({ scope: "refused", code: "busy" }));
    expect(readScopeStatus(refusedFile)).toEqual({ scope: "refused", code: "busy" });

    expect(readScopeStatus(join(testDir, "nonexistent.json"))).toBeNull();

    const invalidFile = join(testDir, "invalid.json");
    writeFileSync(invalidFile, "{ broken json");
    expect(readScopeStatus(invalidFile)).toBeNull();
  });

  it("worker is in leaf", () => {
    const scope: AfScope = {
      run: "run-leaf-test",
      task: "t1",
      attempt: 1,
      statusFile: join(testDir, "status.json"),
    };
    const codexWrapped = wrapCommand(scope, "codex", ["app-server"]);
    expect(codexWrapped.command).toBe("af");
    expect(codexWrapped.args.slice(0, 8)).toEqual([
      "scope",
      "exec",
      "--run",
      "run-leaf-test",
      "--role",
      "worker",
      "--task",
      "t1",
    ]);

    const claudeOptions = executableOptions(
      { kind: "native", path: "/usr/local/bin/claude" },
      scope,
    );
    const execPath = claudeOptions.pathToClaudeCodeExecutable;
    expect(execPath).toBeDefined();
    if (execPath) {
      expect(existsSync(execPath)).toBe(true);
      const scriptContent = readFileSync(execPath, "utf8");
      expect(scriptContent).toContain("'scope' 'exec' '--run' 'run-leaf-test' '--role' 'worker'");
      rmSync(dirname(execPath), { recursive: true, force: true });
    }
  });

  const pinningAf =
    '#!/bin/sh\nexport PATH="/pinned/bin:$PATH"\nwhile [ "$#" -gt 0 ]; do\n  if [ "$1" = "--" ]; then\n    shift\n    exec "$@"\n  fi\n  shift\ndone\n';

  async function runPrintPath(
    scope: AfScope,
    env: NodeJS.ProcessEnv,
    printScript: string,
  ): Promise<string> {
    const child = spawnResolved(
      { kind: "native", path: printScript },
      [],
      { env, stdio: ["ignore", "pipe", "inherit"] },
      { session: "s-path", scope },
    );
    let stdout = "";
    child.stdout?.on("data", (chunk: Buffer) => {
      stdout += chunk.toString("utf8");
    });
    await new Promise<void>((resolve) => child.on("close", () => resolve()));
    return stdout.trim();
  }

  it("worker path is pinned: the runner PATH never reaches af when its path is locked", async () => {
    const fakeAfPath = join(testDir, "fake-af.sh");
    writeFileSync(fakeAfPath, pinningAf);
    chmodSync(fakeAfPath, 0o755);
    const printScript = join(testDir, "print-path.sh");
    writeFileSync(printScript, '#!/bin/sh\necho "$PATH"\n');
    chmodSync(printScript, 0o755);

    const seen = await runPrintPath(
      {
        run: "run-path-test",
        task: "t1",
        attempt: 1,
        statusFile: join(testDir, "status.json"),
        afPath: fakeAfPath,
      },
      { PATH: "/mutated/runner/path:/usr/bin:/bin" },
      printScript,
    );

    expect(seen.startsWith("/pinned/bin")).toBe(true);
    expect(seen).not.toContain("/mutated/runner/path");
  });

  it("disable proof: without a locked absolute af path the runner PATH leaks into the worker", async () => {
    const binDir = join(testDir, "bin");
    mkdirSync(binDir, { recursive: true });
    const onPathAf = join(binDir, "af");
    writeFileSync(onPathAf, pinningAf);
    chmodSync(onPathAf, 0o755);
    const printScript = join(testDir, "print-path.sh");
    writeFileSync(printScript, '#!/bin/sh\necho "$PATH"\n');
    chmodSync(printScript, 0o755);

    const seen = await runPrintPath(
      { run: "run-path-leak", task: "t1", attempt: 1, statusFile: join(testDir, "status.json") },
      { PATH: `${binDir}:/mutated/runner/path:/usr/bin:/bin` },
      printScript,
    );

    expect(seen.startsWith("/pinned/bin")).toBe(true);
    expect(seen).toContain("/mutated/runner/path");
  });

  it("refuses a relative af path and an empty or NUL status file before building any command", () => {
    const scope: AfScope = { run: "r", attempt: 1, statusFile: join(testDir, "s.json") };
    expect(() => wrapCommand({ ...scope, afPath: "bin/af" }, "codex")).toThrow(/absolute/);
    expect(() => wrapperScript(scope, "codex", "./af")).toThrow(/absolute/);
    expect(() => wrapCommand({ ...scope, statusFile: "" }, "codex")).toThrow(/status file/);
    expect(() => wrapCommand({ ...scope, statusFile: "a\0b" }, "codex")).toThrow(/status file/);
  });

  it("spawnResolved logs the af-wrapped worker under its session in <home>/spawn-log.jsonl", async () => {
    const previousHome = process.env.CODEDEN_HOME;
    const previousTest = process.env.AFDESK_TEST;
    process.env.CODEDEN_HOME = join(testDir, "home");
    process.env.AFDESK_TEST = "1";
    try {
      const fakeAfPath = join(testDir, "fake-af.sh");
      writeFileSync(fakeAfPath, pinningAf);
      chmodSync(fakeAfPath, 0o755);
      const printScript = join(testDir, "print-path.sh");
      writeFileSync(printScript, '#!/bin/sh\necho "$PATH"\n');
      chmodSync(printScript, 0o755);

      await runPrintPath(
        {
          run: "run-log",
          attempt: 1,
          statusFile: join(testDir, "status.json"),
          afPath: fakeAfPath,
        },
        { PATH: "/usr/bin:/bin" },
        printScript,
      );

      const lines = readFileSync(join(testDir, "home", "spawn-log.jsonl"), "utf8")
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line));
      expect(lines).toEqual([{ pid: expect.any(Number), argv0: fakeAfPath, session: "s-path" }]);
    } finally {
      if (previousHome === undefined) delete process.env.CODEDEN_HOME;
      else process.env.CODEDEN_HOME = previousHome;
      if (previousTest === undefined) delete process.env.AFDESK_TEST;
      else process.env.AFDESK_TEST = previousTest;
    }
  });

  it("wrapperScript injects scope.execArgs after executable and preserves suffix tokens verbatim", async () => {
    const fakeAfPath = join(testDir, "fake-af.sh");
    writeFileSync(fakeAfPath, pinningAf);
    chmodSync(fakeAfPath, 0o755);
    const echoArgs = join(testDir, "echo-args.sh");
    writeFileSync(echoArgs, '#!/bin/sh\nprintf "%s\\n" "$@"\n');
    chmodSync(echoArgs, 0o755);

    const scope: AfScope = {
      run: "run-exec-args",
      task: "t1",
      attempt: 1,
      statusFile: join(testDir, "status.json"),
      afPath: fakeAfPath,
      execArgs: ["--model", "claude-fix[1M]", "--effort", "high"],
    };

    const script = wrapperScript(scope, echoArgs);
    expect(script).toContain("'--model' 'claude-fix[1M]' '--effort' 'high' \"$@\"");

    const scriptPath = join(testDir, "wrap.sh");
    writeFileSync(scriptPath, script, { mode: 0o755 });
    chmodSync(scriptPath, 0o755);

    const { spawnSync } = await import("node:child_process");
    const result = spawnSync(scriptPath, ["--sdk-flag", "val"], { encoding: "utf8" });
    expect(result.status).toBe(0);
    expect(result.stdout.trim().split("\n")).toEqual([
      "--model",
      "claude-fix[1M]",
      "--effort",
      "high",
      "--sdk-flag",
      "val",
    ]);
  });
});
