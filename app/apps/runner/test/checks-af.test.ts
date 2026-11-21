import { mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { executeCommand, type RunnerCore } from "../src/commands";
import { CommandError } from "../src/errors";
import { ProcessSupervisor } from "../src/process/supervisor";
import { CheckRunner } from "../src/workspace/checks";

describe("Checks and browser auxiliary shutoff for af sessions", () => {
  let baseDir: string;
  let supervisor: ProcessSupervisor;
  let checks: CheckRunner;

  beforeAll(() => {
    baseDir = join(tmpdir(), `checks-af-${Date.now()}-${Math.random().toString(36).slice(2)}`);
    mkdirSync(baseDir, { recursive: true });
    supervisor = new ProcessSupervisor();
    checks = new CheckRunner(supervisor, process.env);
  });

  afterAll(() => {
    rmSync(baseDir, { recursive: true, force: true });
  });

  const makeCore = (afSessionIds: Set<string>): RunnerCore => ({
    home: baseDir,
    backend: "local",
    version: "1.0.0",
    host: {
      isAfSession: (id: string) => afSessionIds.has(id),
    } as unknown as RunnerCore["host"],
    checks,
    browser: {
      execute: async () => ({}),
    } as unknown as RunnerCore["browser"],
    terminals: {} as unknown as RunnerCore["terminals"],
    supervisor,
    registry: {} as unknown as RunnerCore["registry"],
    files: {} as unknown as RunnerCore["files"],
    journal: {} as unknown as RunnerCore["journal"],
    startedAt: new Date().toISOString(),
    emit: () => {},
    isDraining: () => false,
    drain: () => {},
    configureMcp: () => null,
    mcpResponse: () => {},
    shutdown: async () => {},
  });

  it("checks loop is off for af session: refuses check.run for af session", async () => {
    const core = makeCore(new Set(["s-af-1"]));
    const normalDir = join(baseDir, "normal-cwd");
    mkdirSync(normalDir, { recursive: true });

    await expect(
      executeCommand(core, {
        name: "check.run",
        sessionId: "s-af-1",
        cwd: normalDir,
        command: "echo test",
        timeoutMs: 5000,
      }),
    ).rejects.toThrow(CommandError);

    await expect(
      executeCommand(core, {
        name: "check.run",
        sessionId: "s-af-1",
        cwd: normalDir,
        command: "echo test",
        timeoutMs: 5000,
      }),
    ).rejects.toMatchObject({ code: "unsupported" });
  });

  it("checks loop is off for af session: refuses check.run for af worktree directory", async () => {
    const core = makeCore(new Set());
    const afWorktreeDir = join(baseDir, "int-run-xyz");
    mkdirSync(afWorktreeDir, { recursive: true });

    await expect(
      executeCommand(core, {
        name: "check.run",
        sessionId: "s-normal-1",
        cwd: afWorktreeDir,
        command: "echo test",
        timeoutMs: 5000,
      }),
    ).rejects.toMatchObject({ code: "unsupported" });
  });

  it("auxiliary shutoff: refuses browser commands for af session", async () => {
    const core = makeCore(new Set(["s-af-browser"]));
    await expect(
      executeCommand(core, {
        name: "browser.open",
        sessionId: "s-af-browser",
      } as unknown as Parameters<typeof executeCommand>[1]),
    ).rejects.toMatchObject({ code: "unsupported" });
  });

  it("disable proof: check.run succeeds for regular non-af session in normal directory", async () => {
    const core = makeCore(new Set());
    const normalDir = join(baseDir, "normal-dir-2");
    mkdirSync(normalDir, { recursive: true });

    const result = await executeCommand(core, {
      name: "check.run",
      sessionId: "s-normal-ok",
      cwd: normalDir,
      command: "node -e 'console.log(\"ok\")'",
      timeoutMs: 5000,
    });

    expect(result).toMatchObject({ exitCode: 0 });
  });
});
