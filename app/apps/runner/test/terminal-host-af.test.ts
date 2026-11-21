import { existsSync, mkdirSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, relative } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { CommandError } from "../src/errors";
import { ProcessSupervisor } from "../src/process/supervisor";
import { TerminalHost } from "../src/pty/terminal-host";

describe("TerminalHost af worktree protection", () => {
  let baseDir: string;
  let supervisor: ProcessSupervisor;
  let terminalHost: TerminalHost;
  const openedPtyIds: string[] = [];
  const registeredWorktrees = new Set<string>();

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
      isAfWorktree: (cwd: string) => {
        try {
          const canonical = existsSync(cwd) ? realpathSync(cwd) : cwd;
          for (const wt of registeredWorktrees) {
            const canonicalWt = existsSync(wt) ? realpathSync(wt) : wt;
            if (canonical === canonicalWt) return true;
            const rel = relative(canonicalWt, canonical);
            if (!rel.startsWith("..") && !isAbsolute(rel)) return true;
          }
          return false;
        } catch {
          return false;
        }
      },
    });
  });

  afterAll(async () => {
    for (const id of openedPtyIds) {
      await terminalHost.close(id).catch(() => {});
    }
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("terminal refuses registered af worktree cwd", () => {
    const afWorktreeDir = join(baseDir, "af-worktree-alpha");
    mkdirSync(afWorktreeDir, { recursive: true });
    registeredWorktrees.add(afWorktreeDir);

    let thrown: unknown;
    try {
      terminalHost.open({
        name: "pty.open",
        ptyId: "pty-refused-registered",
        cwd: afWorktreeDir,
        cols: 80,
        rows: 24,
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
    expect(terminalHost.ids()).not.toContain("pty-refused-registered");
  });

  it("terminal refuses symlink pointing to registered af worktree", () => {
    const targetDir = join(baseDir, "af-worktree-beta");
    mkdirSync(targetDir, { recursive: true });
    registeredWorktrees.add(targetDir);

    const symlinkDir = join(baseDir, "symlink-to-beta");
    symlinkSync(targetDir, symlinkDir);

    let thrown: unknown;
    try {
      terminalHost.open({
        name: "pty.open",
        ptyId: "pty-refused-symlink",
        cwd: symlinkDir,
        cols: 80,
        rows: 24,
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
    expect(terminalHost.ids()).not.toContain("pty-refused-symlink");
  });

  it("terminal refuses worktree cwd inside .agent-flow directory", () => {
    const afInternalDir = join(baseDir, ".agent-flow", "worktrees", "worker-1");
    mkdirSync(afInternalDir, { recursive: true });

    let thrown: unknown;
    try {
      terminalHost.open({
        name: "pty.open",
        ptyId: "pty-refused-agent-flow",
        cwd: afInternalDir,
        cols: 80,
        rows: 24,
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
    expect(terminalHost.ids()).not.toContain("pty-refused-agent-flow");
  });

  it("terminal allows legitimate user directory matching int-* prefix", async () => {
    const legitDir = join(baseDir, "int-api-gateway");
    mkdirSync(legitDir, { recursive: true });

    const result = terminalHost.open({
      name: "pty.open",
      ptyId: "pty-legit-int",
      cwd: legitDir,
      cols: 80,
      rows: 24,
    });

    openedPtyIds.push("pty-legit-int");
    expect(result.pid).toBeDefined();
    expect(terminalHost.ids()).toContain("pty-legit-int");
    await terminalHost.close("pty-legit-int");
  });

  it("disable proof: opening terminal succeeds when directory is not registered as af worktree", async () => {
    const regularDir = join(baseDir, "regular-allowed-dir");
    mkdirSync(regularDir, { recursive: true });

    const result = terminalHost.open({
      name: "pty.open",
      ptyId: "pty-normal-1",
      cwd: regularDir,
      cols: 80,
      rows: 24,
    });

    openedPtyIds.push("pty-normal-1");
    expect(result.pid).toBeDefined();
    expect(terminalHost.ids()).toContain("pty-normal-1");
    await terminalHost.close("pty-normal-1");
  });
});
