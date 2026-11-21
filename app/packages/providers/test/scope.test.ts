import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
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
    expect(readScopeStatus(admittedFile)).toEqual({ scope: "admitted" });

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
    }
  });

  it("worker path is pinned: child observes pinned PATH and ignores mutated host PATH", async () => {
    const fakeAfPath = join(testDir, "fake-af.sh");
    writeFileSync(
      fakeAfPath,
      '#!/bin/sh\nexport PATH="/pinned/bin:$PATH"\nwhile [ "$#" -gt 0 ]; do\n  if [ "$1" = "--" ]; then\n    shift\n    exec "$@"\n  fi\n  shift\ndone\n',
    );
    chmodSync(fakeAfPath, 0o755);

    const printScript = join(testDir, "print-path.sh");
    writeFileSync(printScript, '#!/bin/sh\necho "$PATH"\n');
    chmodSync(printScript, 0o755);

    const scope: AfScope = {
      run: "run-path-test",
      task: "t1",
      attempt: 1,
      statusFile: join(testDir, "status.json"),
      afPath: fakeAfPath,
    };

    const originalPath = process.env.PATH;
    process.env.PATH = "/mutated/runner/path:/usr/bin";
    try {
      const wrapped = wrapCommand(scope, printScript, [], fakeAfPath);
      const child = spawnResolved({ kind: "native", path: wrapped.command }, wrapped.args, {
        env: { PATH: process.env.PATH },
      });

      let stdout = "";
      child.stdout?.on("data", (chunk: Buffer) => {
        stdout += chunk.toString("utf8");
      });

      await new Promise<void>((resolve) => {
        child.on("close", () => resolve());
      });

      expect(stdout.trim().startsWith("/pinned/bin:")).toBe(true);
    } finally {
      process.env.PATH = originalPath;
    }
  });

  it("disable proof: worker path is NOT pinned when wrapping is bypassed", async () => {
    const printScript = join(testDir, "print-path.sh");
    writeFileSync(printScript, '#!/bin/sh\necho "$PATH"\n');
    chmodSync(printScript, 0o755);

    const originalPath = process.env.PATH;
    process.env.PATH = "/mutated/runner/path:/usr/bin";
    try {
      const child = spawnResolved({ kind: "native", path: printScript }, [], {
        env: { PATH: process.env.PATH },
      });

      let stdout = "";
      child.stdout?.on("data", (chunk: Buffer) => {
        stdout += chunk.toString("utf8");
      });

      await new Promise<void>((resolve) => {
        child.on("close", () => resolve());
      });

      expect(stdout.trim().startsWith("/pinned/bin:")).toBe(false);
      expect(stdout.trim().startsWith("/mutated/runner/path:")).toBe(true);
    } finally {
      process.env.PATH = originalPath;
    }
  });
});
