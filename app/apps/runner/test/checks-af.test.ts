import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FakeProvider, ProviderRegistry } from "@codeden/providers";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { BrowserManager } from "../src/browser/manager";
import { executeCommand, type RunnerCore } from "../src/commands";
import { ProcessSupervisor } from "../src/process/supervisor";
import { SessionHost } from "../src/session-host";
import { CheckRunner } from "../src/workspace/checks";

describe("Checks and browser auxiliary shutoff for af sessions", () => {
  let baseDir: string;
  let homeDir: string;
  let host: SessionHost;
  let core: RunnerCore;
  let previousHome: string | undefined;
  let previousTest: string | undefined;

  const spawnLog = (): { pid: number; argv0: string; session: string | null }[] => {
    const file = join(homeDir, "spawn-log.jsonl");
    if (!existsSync(file)) return [];
    return readFileSync(file, "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line));
  };

  const check = (sessionId: string, cwd: string) =>
    executeCommand(core, {
      name: "check.run",
      sessionId,
      cwd,
      command: "node -e 'process.exit(0)'",
      timeoutMs: 5000,
    });

  beforeAll(() => {
    previousHome = process.env.CODEDEN_HOME;
    previousTest = process.env.AFDESK_TEST;
    baseDir = mkdtempSync(join(tmpdir(), "checks-af-"));
    homeDir = join(baseDir, "home");
    mkdirSync(homeDir, { recursive: true });
    process.env.CODEDEN_HOME = homeDir;
    process.env.AFDESK_TEST = "1";
    const supervisor = new ProcessSupervisor();
    host = new SessionHost(new ProviderRegistry([new FakeProvider()]), () => {});
    core = {
      home: homeDir,
      backend: "local",
      version: "1.0.0",
      host,
      checks: new CheckRunner(supervisor, process.env),
      browser: { execute: async () => ({}) } as unknown as RunnerCore["browser"],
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
    } as unknown as RunnerCore;
  });

  afterAll(() => {
    if (previousHome === undefined) delete process.env.CODEDEN_HOME;
    else process.env.CODEDEN_HOME = previousHome;
    if (previousTest === undefined) delete process.env.AFDESK_TEST;
    else process.env.AFDESK_TEST = previousTest;
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("checks loop is off for af session: refuses check.run for an af session and spawns nothing", async () => {
    host.registerAfSession("s-af-1");
    const cwd = join(baseDir, "normal-cwd");
    mkdirSync(cwd, { recursive: true });

    await expect(check("s-af-1", cwd)).rejects.toMatchObject({ code: "unsupported" });
    expect(spawnLog().filter((entry) => entry.session === "s-af-1")).toEqual([]);
  });

  it("checks loop is off for af session: refuses check.run in an af worktree, its symlink and .agent-flow", async () => {
    const worktree = join(baseDir, "registered-af-wt");
    const inside = join(worktree, "..hidden");
    const flow = join(baseDir, ".agent-flow", "runs", "r1");
    mkdirSync(inside, { recursive: true });
    mkdirSync(flow, { recursive: true });
    host.registerAfSession("s-af-wt", worktree);
    const link = join(baseDir, "link-to-wt");
    symlinkSync(worktree, link);

    for (const cwd of [worktree, link, inside, flow]) {
      await expect(check("s-other", cwd)).rejects.toMatchObject({ code: "unsupported" });
    }
    expect(spawnLog().filter((entry) => entry.session === "s-other")).toEqual([]);
  });

  it("auxiliary shutoff: refuses browser commands for an af session or an af worktree", async () => {
    host.registerAfSession("s-af-browser");
    await expect(
      executeCommand(core, {
        name: "browser.open",
        sessionId: "s-af-browser",
      } as unknown as Parameters<typeof executeCommand>[1]),
    ).rejects.toMatchObject({ code: "unsupported" });
  });

  it("the browser manager itself refuses an af session before launching Chromium", async () => {
    const launch = vi.fn(async () => {
      throw new Error("launched");
    });
    const manager = new BrowserManager({
      stream: () => {},
      isAfSession: (id) => id === "s-af-direct",
      launch,
    });

    await expect(manager.open("s-af-direct")).rejects.toMatchObject({ code: "unsupported" });
    expect(launch).not.toHaveBeenCalled();
    await expect(manager.open("s-regular")).rejects.toThrow("launched");
    expect(launch).toHaveBeenCalledTimes(1);
  });

  it("allows check.run in a user folder named int-api and logs its shell under the session", async () => {
    const legit = join(baseDir, "int-api");
    mkdirSync(legit, { recursive: true });

    const result = await check("s-legit-int", legit);

    expect(result).toMatchObject({ exitCode: 0 });
    expect(spawnLog().some((entry) => entry.session === "s-legit-int")).toBe(true);
  });
});
