import { type ChildProcess, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { RUNNER_PROTOCOL_VERSION, type RunnerLock } from "@codeden/contracts";
import { afterEach, beforeEach, expect } from "vitest";
import { type RunningRunner, startRunner } from "../src";
import { removeDir, tempDir } from "./helpers";

export function lockOf(over: Partial<RunnerLock>): RunnerLock {
  return {
    pid: 1,
    port: 1,
    token: "n".repeat(64),
    version: "test",
    protocolVersion: RUNNER_PROTOCOL_VERSION,
    runnerId: "other",
    startedAt: new Date().toISOString(),
    providers: [],
    ...over,
  };
}

export async function closedPort(): Promise<number> {
  const server = createServer();
  const listening = once(server, "listening");
  server.listen(0, "127.0.0.1");
  await listening;
  const { port } = server.address() as { port: number };
  await new Promise<void>((resolve) => server.close(() => resolve()));
  return port;
}

export function useRunnerTakeoverFixture() {
  const children: ChildProcess[] = [];
  const fixture = {
    home: "",
    runner: undefined as RunningRunner | undefined,

    async startRunner(options: Parameters<typeof startRunner>[0]): Promise<RunningRunner> {
      fixture.runner = await startRunner(options);
      return fixture.runner;
    },

    writeLockFile(lock: RunnerLock): void {
      mkdirSync(join(fixture.home, "runner"), { recursive: true });
      writeFileSync(join(fixture.home, "runner", "runner.json"), JSON.stringify(lock));
    },

    scriptPath(directory: string, filename: string): string {
      const dir = join(fixture.home, directory);
      mkdirSync(dir, { recursive: true });
      const path = join(dir, filename);
      writeFileSync(path, "");
      return path;
    },

    async idleProcess(args: string[]): Promise<ChildProcess> {
      const dummyDir = mkdtempSync(join(fixture.home, "dummy-"));
      const dummy = join(dummyDir, "runner.js");
      writeFileSync(dummy, 'setInterval(() => {}, 1000); process.send("ready");');
      const child = spawn(process.execPath, [dummy, ...args], {
        stdio: ["ignore", "ignore", "ignore", "ipc"],
      });
      children.push(child);
      const message = await Promise.race([
        once(child, "message").then(([value]) => value),
        once(child, "exit").then(([code, signal]) => {
          throw new Error(`Idle runner exited before it was ready (${code ?? signal})`);
        }),
      ]);
      expect(message).toBe("ready");
      child.disconnect();
      return child;
    },
  };

  beforeEach(() => {
    fixture.home = tempDir("codeden-takeover-");
  });
  afterEach(async () => {
    await fixture.runner?.close();
    fixture.runner = undefined;
    for (const child of children.splice(0)) {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    }
    removeDir(fixture.home);
  });
  return fixture;
}
