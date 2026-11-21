import { mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { FakeProvider, ProviderRegistry } from "@codeden/providers";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { ProcessSupervisor } from "../src/process/supervisor";
import { isAlive, killTreeAndOrphans, listDescendants } from "../src/process/tree";
import { SessionHost } from "../src/session-host";
import { makeRepo, removeDir } from "./helpers";

describe("SessionHost afScope integration and leaf cleanup", () => {
  let baseDir: string;
  let testRepo: string;
  let supervisor: ProcessSupervisor;
  let host: SessionHost;
  const fake = new FakeProvider();
  const registry = new ProviderRegistry([fake]);

  beforeAll(() => {
    baseDir = join(
      tmpdir(),
      `session-host-af-${Date.now()}-${Math.random().toString(36).slice(2)}`,
    );
    mkdirSync(baseDir, { recursive: true });
    testRepo = makeRepo();
    supervisor = new ProcessSupervisor();
    host = new SessionHost(registry, () => {});
  });

  afterAll(async () => {
    await host.closeAll();
    removeDir(testRepo);
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("runner death ends leaf: killTreeAndOrphans terminates supervisor child and descendants", async () => {
    const script = `
      const { spawn } = require("child_process");
      const c = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"]);
      setInterval(() => {}, 1000);
    `;
    const child = supervisor.spawn(process.execPath, ["-e", script], {
      cwd: baseDir,
      label: "test-leaf-worker",
    });

    const childPid = child.pid;
    expect(childPid).toBeDefined();
    if (!childPid) return;

    await new Promise((resolve) => setTimeout(resolve, 300));

    expect(isAlive(childPid)).toBe(true);
    const descendants = await listDescendants(childPid);

    await killTreeAndOrphans(childPid, { startedAt: Date.now() });
    await new Promise((resolve) => setTimeout(resolve, 300));

    expect(isAlive(childPid)).toBe(false);
    for (const pid of descendants) {
      expect(isAlive(pid)).toBe(false);
    }
  });

  it("afScope shuts off checkpoints in git worktree", async () => {
    const opts: SessionOptions = {
      sessionId: "s-af-checkpoints",
      role: "agent",
      cwd: testRepo,
      autonomy: "auto",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
      afScope: {
        run: "run-cp-test",
        task: "task-1",
        attempt: 1,
        statusFile: join(baseDir, "status.json"),
      },
    };

    await host.start({
      name: "session.start",
      sessionId: "s-af-checkpoints",
      providerId: "fake",
      options: opts,
    });

    expect(host.isAfSession("s-af-checkpoints")).toBe(true);
    const hosted = (
      host as unknown as {
        sessions: Map<string, { checkpoints: boolean }>;
      }
    ).sessions.get("s-af-checkpoints");
    expect(hosted).toBeDefined();
    expect(hosted?.checkpoints).toBe(false);
  });

  it("disable proof: non-af session in git worktree has checkpoints enabled", async () => {
    const opts: SessionOptions = {
      sessionId: "s-normal-checkpoints",
      role: "agent",
      cwd: testRepo,
      autonomy: "auto",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
    };

    await host.start({
      name: "session.start",
      sessionId: "s-normal-checkpoints",
      providerId: "fake",
      options: opts,
    });

    expect(host.isAfSession("s-normal-checkpoints")).toBe(false);
    const hosted = (
      host as unknown as {
        sessions: Map<string, { checkpoints: boolean }>;
      }
    ).sessions.get("s-normal-checkpoints");
    expect(hosted).toBeDefined();
    expect(hosted?.checkpoints).toBe(true);
  });
});
