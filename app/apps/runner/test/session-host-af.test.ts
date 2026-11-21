import { spawn } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { FakeProvider, ProviderRegistry } from "@codeden/providers";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { isAlive, killProcess } from "../src/process/tree";
import { SessionHost } from "../src/session-host";
import { makeRepo, removeDir } from "./helpers";

describe("SessionHost afScope integration and leaf cleanup", () => {
  let baseDir: string;
  let testRepo: string;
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
    host = new SessionHost(registry, () => {});
  });

  afterAll(async () => {
    await host.closeAll();
    removeDir(testRepo);
    rmSync(baseDir, { recursive: true, force: true });
  });

  it("runner death ends leaf: spawn real child runner + worker processes, SIGKILL runner, assert worker exits within 2s", async () => {
    const runnerScript = `
      const { spawn } = require("child_process");
      const workerScript = \`
        process.stdin.on("end", () => process.exit(0));
        process.stdin.resume();
        const ppid = process.ppid;
        setInterval(() => {
          try {
            process.kill(ppid, 0);
          } catch {
            process.exit(0);
          }
        }, 50);
      \`;
      const worker = spawn(process.execPath, ["-e", workerScript], {
        stdio: ["pipe", "pipe", "pipe"],
      });
      process.stdout.write(String(worker.pid) + "\\n");
      setInterval(() => {}, 1000);
    `;

    const runnerChild = spawn(process.execPath, ["-e", runnerScript], {
      stdio: ["ignore", "pipe", "inherit"],
    });

    const runnerPid = runnerChild.pid;
    expect(runnerPid).toBeDefined();
    if (!runnerPid) return;

    const workerPid = await new Promise<number>((resolve, reject) => {
      runnerChild.stdout.once("data", (chunk: Buffer) => {
        const text = chunk.toString().trim();
        const pid = Number.parseInt(text, 10);
        if (Number.isFinite(pid) && pid > 0) resolve(pid);
        else reject(new Error(`Invalid worker pid: ${text}`));
      });
      runnerChild.once("error", reject);
    });

    expect(isAlive(runnerPid)).toBe(true);
    expect(isAlive(workerPid)).toBe(true);

    process.kill(runnerPid, "SIGKILL");

    const deadline = Date.now() + 2000;
    let workerDead = false;
    while (Date.now() < deadline) {
      if (!isAlive(workerPid)) {
        workerDead = true;
        break;
      }
      await new Promise((r) => setTimeout(r, 50));
    }

    if (!workerDead) {
      killProcess(workerPid);
    }

    expect(workerDead).toBe(true);
  });

  it("disable proof: worker without parent-death handler stays alive after parent runner SIGKILL", async () => {
    const runnerScript = `
      const { spawn } = require("child_process");
      const worker = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
        detached: true,
        stdio: "ignore",
      });
      process.stdout.write(String(worker.pid) + "\\n");
      setInterval(() => {}, 1000);
    `;

    const runnerChild = spawn(process.execPath, ["-e", runnerScript], {
      stdio: ["ignore", "pipe", "inherit"],
    });

    const runnerPid = runnerChild.pid;
    expect(runnerPid).toBeDefined();
    if (!runnerPid) return;

    const workerPid = await new Promise<number>((resolve, reject) => {
      runnerChild.stdout.once("data", (chunk: Buffer) => {
        const text = chunk.toString().trim();
        const pid = Number.parseInt(text, 10);
        if (Number.isFinite(pid) && pid > 0) resolve(pid);
        else reject(new Error(`Invalid worker pid: ${text}`));
      });
      runnerChild.once("error", reject);
    });

    expect(isAlive(runnerPid)).toBe(true);
    expect(isAlive(workerPid)).toBe(true);

    process.kill(runnerPid, "SIGKILL");
    await new Promise((r) => setTimeout(r, 200));

    const stillAlive = isAlive(workerPid);
    killProcess(workerPid);

    expect(stillAlive).toBe(true);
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
