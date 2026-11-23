import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { RunnerEvent, SessionOptions } from "@codeden/contracts";
import { FakeProvider, ProviderRegistry, type ProviderSession } from "@codeden/providers";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { isAlive } from "../src/process/tree";
import { SessionHost } from "../src/session-host";
import { makeRepo, removeDir } from "./helpers";

const here = dirname(fileURLToPath(import.meta.url));
const APP_ROOT = join(here, "..", "..", "..");

class CrashingProvider extends FakeProvider {
  override async openSession(): Promise<ProviderSession> {
    return {
      events: (async function* () {
        yield* [];
        throw new Error("provider died");
      })(),
      send: async () => {},
      interrupt: async () => {},
      respond: async () => {},
      close: async () => {},
      resumeToken: () => undefined,
    };
  }
}

class RefusingProvider extends FakeProvider {
  override async openSession(): Promise<ProviderSession> {
    throw new Error("scope_refused: busy");
  }
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

async function until(condition: () => boolean, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (condition()) return true;
    await sleep(25);
  }
  return condition();
}

describe("SessionHost afScope integration and leaf cleanup", () => {
  let baseDir: string;
  let repoDir: string;

  beforeAll(() => {
    baseDir = mkdtempSync(join(tmpdir(), "session-host-af-"));
    repoDir = makeRepo();
  });

  afterAll(() => {
    removeDir(repoDir);
    rmSync(baseDir, { recursive: true, force: true });
  });

  const options = (sessionId: string, statusFile: string, withScope = true): SessionOptions => ({
    sessionId,
    role: "agent",
    cwd: repoDir,
    autonomy: "auto",
    mcpServers: [],
    additionalDirectories: [],
    planMode: false,
    ...(withScope
      ? { afScope: { run: `run-${sessionId}`, task: "t1", attempt: 1, statusFile } }
      : {}),
  });

  const hostWith = (provider: FakeProvider) => {
    const events: RunnerEvent[] = [];
    const host = new SessionHost(new ProviderRegistry([provider]), (event) => events.push(event));
    return { host, events };
  };

  const processEvents = (events: RunnerEvent[], sessionId: string) =>
    events.filter(
      (event): event is Extract<RunnerEvent, { kind: "session.process" }> =>
        event.kind === "session.process" && event.sessionId === sessionId,
    );

  const spawnLeaf = async (extraEnv: Record<string, string>) => {
    const dir = mkdtempSync(join(baseDir, "leaf-"));
    const fakeAf = join(dir, "af");
    writeFileSync(
      fakeAf,
      `#!/bin/sh\nexec '${process.execPath}' '${join(here, "fixtures", "fake-af.mjs")}' "$@"\n`,
      { mode: 0o755 },
    );
    const statusFile = join(dir, "status.json");
    const runner = spawn(
      process.execPath,
      ["--import", "tsx", join(here, "fixtures", "leaf-runner.ts"), fakeAf, statusFile],
      {
        cwd: APP_ROOT,
        stdio: ["ignore", "pipe", "inherit"],
        env: { ...process.env, ...extraEnv },
      },
    );
    const runnerPid = runner.pid;
    if (!runnerPid) throw new Error("runner did not start");
    await new Promise<void>((resolve, reject) => {
      runner.stdout.once("data", () => resolve());
      runner.once("error", reject);
      runner.once("exit", () => reject(new Error("runner exited early")));
    });
    await until(() => existsSync(statusFile), 5000);
    const status = JSON.parse(readFileSync(statusFile, "utf8")) as { worker: number; path: string };
    return { runnerPid, workerPid: status.worker, status };
  };

  it("runner death ends leaf: SIGKILL of the runner takes the af-wrapped worker with it within 2s", async () => {
    const { runnerPid, workerPid, status } = await spawnLeaf({});
    expect(status.path).toBeNull();
    expect(isAlive(workerPid)).toBe(true);

    process.kill(runnerPid, "SIGKILL");

    const gone = await until(() => !isAlive(workerPid), 2000);
    if (!gone) process.kill(workerPid, "SIGKILL");
    expect(gone).toBe(true);
  });

  it("disable proof: without the supervisor's parent-death handling the worker outlives a SIGKILLed runner", async () => {
    const { runnerPid, workerPid } = await spawnLeaf({ FAKE_AF_IGNORE_PARENT_DEATH: "1" });

    process.kill(runnerPid, "SIGKILL");
    await sleep(600);

    const survived = isAlive(workerPid);
    try {
      process.kill(workerPid, "SIGKILL");
    } catch {}
    expect(survived).toBe(true);
  });

  it("afScope shuts off checkpoints in a git worktree, a regular session keeps them", async () => {
    const { host } = hostWith(new FakeProvider());
    await host.start({
      name: "session.start",
      sessionId: "s-af-checkpoints",
      providerId: "fake",
      options: options("s-af-checkpoints", join(baseDir, "status-cp.json")),
    });
    await host.start({
      name: "session.start",
      sessionId: "s-normal-checkpoints",
      providerId: "fake",
      options: options("s-normal-checkpoints", join(baseDir, "unused.json"), false),
    });

    const hosted = (host as unknown as { sessions: Map<string, { checkpoints: boolean }> })
      .sessions;
    expect(hosted.get("s-af-checkpoints")?.checkpoints).toBe(false);
    expect(hosted.get("s-normal-checkpoints")?.checkpoints).toBe(true);
    await host.closeAll();
  });

  it("af session crash is reported as an exit with the diagnostic and stays an af session afterwards", async () => {
    const { host, events } = hostWith(new CrashingProvider());
    await host.start({
      name: "session.start",
      sessionId: "s-af-crash",
      providerId: "fake",
      options: options("s-af-crash", join(baseDir, "status-crash.json")),
    });
    await until(() => processEvents(events, "s-af-crash").some((e) => e.state === "exited"), 2000);

    const exits = processEvents(events, "s-af-crash").filter((e) => e.state !== "starting");
    const last = exits.at(-1);
    expect(last).toMatchObject({
      state: "exited",
      exitCode: 1,
      reason: "ended",
      error: { code: "provider_crashed", message: "provider died" },
    });
    expect(exits.some((e) => e.state === "crashed")).toBe(false);
    expect(host.isAfSession("s-af-crash")).toBe(true);
  });

  it("releases an af session when sending its first turn fails", async () => {
    const provider = new FakeProvider();
    const sessionId = "s-af-start-rejected";
    const sessionOptions = options(sessionId, join(baseDir, "status-start-rejected.json"));
    const worker = await provider.openSession(sessionOptions);
    vi.spyOn(worker, "send").mockRejectedValue(new Error("turn start rejected"));
    vi.spyOn(provider, "openSession").mockResolvedValue(worker);
    const { host } = hostWith(provider);

    try {
      await expect(
        host.start({
          name: "session.start",
          sessionId,
          providerId: "fake",
          options: sessionOptions,
          input: { text: "Run af status", attachments: [] },
        }),
      ).rejects.toThrow("turn start rejected");
      expect(host.list()).toEqual([]);
    } finally {
      await host.closeAll();
    }
  });

  it("disable proof: a regular session crash is still reported as crashed", async () => {
    const { host, events } = hostWith(new CrashingProvider());
    await host.start({
      name: "session.start",
      sessionId: "s-normal-crash",
      providerId: "fake",
      options: options("s-normal-crash", join(baseDir, "unused-crash.json"), false),
    });
    await until(
      () => processEvents(events, "s-normal-crash").some((e) => e.state === "crashed"),
      2000,
    );

    expect(processEvents(events, "s-normal-crash").some((e) => e.state === "crashed")).toBe(true);
    expect(host.isAfSession("s-normal-crash")).toBe(false);
  });

  it("removes a stale status file before launching and reports a refused open as scope_refused", async () => {
    const { host, events } = hostWith(new RefusingProvider());
    const statusFile = join(baseDir, "stale-status.json");
    mkdirSync(dirname(statusFile), { recursive: true });
    writeFileSync(statusFile, JSON.stringify({ scope: "refused", code: "busy" }));

    await expect(
      host.start({
        name: "session.start",
        sessionId: "s-af-refused",
        providerId: "fake",
        options: options("s-af-refused", statusFile),
      }),
    ).rejects.toMatchObject({ code: "scope_refused" });

    expect(existsSync(statusFile)).toBe(false);
    expect(processEvents(events, "s-af-refused").some((e) => e.state === "crashed")).toBe(false);
    expect(processEvents(events, "s-af-refused").at(-1)).toMatchObject({
      state: "exited",
      reason: "ended",
    });
  });

  it("refuses queued delivery when a hosted worker has exited or another AF role is alive", async () => {
    let workerAlive = true;
    const send = vi.fn(async () => {});
    const steer = vi.fn(async () => {});
    class LingeringProvider extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        const session = await super.openSession(opts);
        return {
          events: session.events,
          hasLiveWorker: () => opts.afScope?.role === "reviewer" || workerAlive,
          send,
          steer,
          respond: session.respond.bind(session),
          interrupt: session.interrupt.bind(session),
          close: session.close.bind(session),
          resumeToken: session.resumeToken.bind(session),
        };
      }
    }

    const { host } = hostWith(new LingeringProvider());
    const input = { text: "queued work", attachments: [] };
    try {
      for (const role of ["worker", "reviewer"] as const) {
        const opts = options(role, join(baseDir, `status-${role}.json`));
        if (!opts.afScope) throw new Error("missing AF scope");
        opts.afScope.role = role;
        await host.start({
          name: "session.start",
          sessionId: role,
          providerId: "fake",
          options: opts,
        });
      }
      expect(host.list().find((session) => session.sessionId === "worker")?.liveWorker).toBe(true);
      workerAlive = false;
      expect(host.list().map((session) => session.sessionId)).toEqual(["worker", "reviewer"]);
      expect(host.list().some((session) => session.liveWorker)).toBe(false);

      for (const sessionId of ["worker", "reviewer", "exited-worker"]) {
        await expect(
          host.send({ name: "session.send", sessionId, input, requireLiveWorker: true }),
        ).rejects.toMatchObject({ code: "af_no_live_worker" });
        await expect(
          host.steer({ name: "session.steer", sessionId, input, requireLiveWorker: true }),
        ).rejects.toMatchObject({ code: "af_no_live_worker" });
      }
      expect(send).not.toHaveBeenCalled();
      expect(steer).not.toHaveBeenCalled();
    } finally {
      await host.closeAll();
    }
  });
});
