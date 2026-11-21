import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FakeProvider, ProviderRegistry } from "@codeden/providers";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { CommandError } from "../src/errors";
import { ProcessSupervisor } from "../src/process/supervisor";
import { TerminalHost } from "../src/pty/terminal-host";
import { SessionHost } from "../src/session-host";

describe("TerminalHost af worktree protection", () => {
  let baseDir: string;
  let host: SessionHost;
  let terminalHost: TerminalHost;
  const opened: string[] = [];

  const openIn = (ptyId: string, cwd: string, sessionId?: string) =>
    terminalHost.open({
      name: "pty.open",
      ptyId,
      cwd,
      cols: 80,
      rows: 24,
      ...(sessionId ? { sessionId } : {}),
    });

  const refusal = (ptyId: string, cwd: string, sessionId?: string): unknown => {
    try {
      openIn(ptyId, cwd, sessionId);
    } catch (error) {
      return error;
    }
    opened.push(ptyId);
    return undefined;
  };

  beforeAll(() => {
    baseDir = mkdtempSync(join(tmpdir(), "terminal-host-af-"));
    host = new SessionHost(new ProviderRegistry([new FakeProvider()]), () => {});
    terminalHost = new TerminalHost({
      stream: () => {},
      emit: () => {},
      supervisor: new ProcessSupervisor(),
      maxLines: 100,
      maxChars: 1000,
      isAfWorktree: (cwd) => host.isAfWorktree(cwd),
      isAfSession: (id) => host.isAfSession(id),
    });
  });

  afterAll(async () => {
    for (const id of opened) await terminalHost.close(id).catch(() => {});
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("terminal refuses a registered af worktree, a symlink to it and a subfolder named ..hidden", () => {
    const worktree = join(baseDir, "af-worktree-alpha");
    mkdirSync(join(worktree, "..hidden"), { recursive: true });
    host.registerAfSession("s-alpha", worktree);
    const link = join(baseDir, "link-to-alpha");
    symlinkSync(worktree, link);

    for (const [ptyId, cwd] of [
      ["pty-direct", worktree],
      ["pty-link", link],
      ["pty-hidden", join(worktree, "..hidden")],
    ] as const) {
      const thrown = refusal(ptyId, cwd);
      expect(thrown).toBeInstanceOf(CommandError);
      expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
      expect(terminalHost.ids()).not.toContain(ptyId);
    }
  });

  it("terminal refuses cwd inside .agent-flow, also through a symlink", () => {
    const inside = join(baseDir, ".agent-flow", "worktrees", "worker-1");
    mkdirSync(inside, { recursive: true });
    const link = join(baseDir, "innocent-link");
    symlinkSync(inside, link);

    for (const [ptyId, cwd] of [
      ["pty-agent-flow", inside],
      ["pty-agent-flow-link", link],
    ] as const) {
      const thrown = refusal(ptyId, cwd);
      expect(thrown).toBeInstanceOf(CommandError);
      expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
    }
  });

  it("terminal refuses a pty of an af session whatever its cwd", () => {
    host.registerAfSession("s-af-pty");
    const plain = join(baseDir, "plain-for-af-session");
    mkdirSync(plain, { recursive: true });
    const thrown = refusal("pty-af-session", plain, "s-af-pty");
    expect(thrown).toBeInstanceOf(CommandError);
    expect((thrown as CommandError).code).toBe("af_worktree_forbidden");
  });

  it("terminal allows a user folder named int-api and a non-af session", async () => {
    const legit = join(baseDir, "int-api");
    mkdirSync(legit, { recursive: true });
    expect(refusal("pty-int-api", legit, "s-regular")).toBeUndefined();
    expect(terminalHost.ids()).toContain("pty-int-api");
  });

  it("disable proof: the same folder opens once it is not registered as an af worktree", () => {
    const unregistered = join(baseDir, "never-registered");
    mkdirSync(unregistered, { recursive: true });
    expect(refusal("pty-unregistered", unregistered)).toBeUndefined();
  });
});
