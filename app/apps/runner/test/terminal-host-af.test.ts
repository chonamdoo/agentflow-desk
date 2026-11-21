import { mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { CommandError } from "../src/errors";
import { ProcessSupervisor } from "../src/process/supervisor";
import { TerminalHost } from "../src/pty/terminal-host";

describe("TerminalHost af worktree protection", () => {
  let baseDir: string;
  let supervisor: ProcessSupervisor;
  let terminalHost: TerminalHost;
  const openedPtyIds: string[] = [];

  beforeAll(() => {
    baseDir = join(
      tmpdir(),
      `terminal-host-af-${Date.now()}-${Math.random().toString(36).slice(2)}`,
    );
    mkdirSync(baseDir, { recursive: true });
    process.env.AFDESK_TEST = "1";
    supervisor = new ProcessSupervisor();
    terminalHost = new TerminalHost({
      stream: () => {},
      emit: () => {},
      supervisor,
      maxLines: 100,
      maxChars: 1000,
    });
  });

  afterAll(async () => {
    for (const id of openedPtyIds) {
      await terminalHost.close(id).catch(() => {});
    }
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("terminal refuses worktree cwd matching int-*", () => {
    const afWorktreeDir = join(baseDir, "int-run-abc");
    mkdirSync(afWorktreeDir, { recursive: true });

    let thrown: unknown;
    try {
      terminalHost.open({
        name: "pty.open",
        ptyId: "pty-refused-1",
        cwd: afWorktreeDir,
        cols: 80,
        rows: 24,
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("409");
    expect(terminalHost.ids()).not.toContain("pty-refused-1");
  });

  it("terminal refuses worktree cwd inside .agent-flow directory", () => {
    const afWorktreeDir = join(baseDir, ".agent-flow", "worktrees", "worker-1");
    mkdirSync(afWorktreeDir, { recursive: true });

    let thrown: unknown;
    try {
      terminalHost.open({
        name: "pty.open",
        ptyId: "pty-refused-2",
        cwd: afWorktreeDir,
        cols: 80,
        rows: 24,
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("409");
    expect(terminalHost.ids()).not.toContain("pty-refused-2");
  });

  it("disable proof: opening terminal in regular directory succeeds without 409", async () => {
    const regularDir = join(baseDir, "regular-dir");
    mkdirSync(regularDir, { recursive: true });

    terminalHost.open({
      name: "pty.open",
      ptyId: "pty-normal-1",
      cwd: regularDir,
      cols: 80,
      rows: 24,
    });

    openedPtyIds.push("pty-normal-1");
    expect(terminalHost.ids()).toContain("pty-normal-1");
    await terminalHost.close("pty-normal-1");
  });
});
