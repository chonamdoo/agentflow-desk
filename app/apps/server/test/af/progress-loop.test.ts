import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { InboxItem } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { computeAfInboxItems, resetAfInboxState } from "../../src/af/inbox";
import { type AfCall, type AfInvoker, type AfResult, createAfInvoker } from "../../src/af/invoke";
import {
  AfProgressLoop,
  DEFAULT_CONTROLLER_TIMEOUT_MS,
  getWaitDeadlineInboxItems,
} from "../../src/af/progress-loop";
import {
  type AfBoardAllSnapshot,
  type AfBoardCardRow,
  type AfBoardRunRow,
  ProjectionDb,
} from "../../src/af/projection-db";
import { createAfRuntime } from "../../src/af/runtime";
import { markLoginShellPathApplied, resetLoginShellPathApplied } from "../../src/af/tools";
import { sessions, turns } from "../../src/db/schema";
import type { McpTokenStore } from "../../src/mcp/tokens";
import type { RunnerPort } from "../../src/services/runner-port";
import type { SessionLauncher } from "../../src/services/sessions/launcher";
import { SettingsStore } from "../../src/settings-store";
import { createGithubEnv, type GithubEnv } from "../support/github-env";

function makeSnapshot(
  project: { id: string; path: string },
  cards: AfBoardCardRow[],
  runs: AfBoardRunRow[],
): AfBoardAllSnapshot {
  return {
    schema: "af-board/1",
    projects: [
      {
        id: project.id,
        path: project.path,
        board: {
          schema: "af-board/1",
          cards,
          runs,
        },
      },
    ],
  };
}

function makeRun(run: string, overrides: Partial<AfBoardRunRow> = {}): AfBoardRunRow {
  return {
    run,
    desired: "live",
    intent_pending: false,
    origin: `card:${run}`,
    request_id: `req-${run}`,
    attempt: { task: "t1", n: 1 },
    waiting_on: "none",
    scope: { frozen: false, leaves: [] },
    cleanup: { pending: [], recovery: [] },
    lock: { held: false },
    card_state: "IDLE",
    host: "desktop-local",
    ...overrides,
  };
}

function makeCard(run: string, overrides: Partial<AfBoardCardRow> = {}): AfBoardCardRow {
  return {
    key: `card:${run}`,
    origin: `card:${run}`,
    title: `Card ${run}`,
    provider: "claude",
    host: "desktop-local",
    request_id: `req-${run}`,
    run,
    card_state: "IDLE",
    ...overrides,
  };
}

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

describe("AfProgressLoop (M2 C19)", () => {
  let env: GithubEnv;
  let projDir: string;
  let db: ProjectionDb;
  let calls: AfCall[];
  let simulatedNow: number;
  const localHost = "desktop-local";

  beforeEach(() => {
    resetAfInboxState();
    env = createGithubEnv();
    projDir = mkdtempSync(join(tmpdir(), "af-progress-test-"));
    db = new ProjectionDb(join(projDir, "projection.db"));
    calls = [];
    simulatedNow = 1_700_000_000_000;
  });

  afterEach(async () => {
    resetLoginShellPathApplied();
    db.close();
    await env.close();
    rmSync(projDir, { recursive: true, force: true });
  });

  it("controller stage runs without worker and survives a 150s gate", async () => {
    vi.useFakeTimers();
    try {
      db.applySnapshot(
        makeSnapshot(
          env.githubProject,
          [makeCard("run-verify", { card_state: "IDLE" })],
          [
            makeRun("run-verify", {
              card_state: "IDLE",
              waiting: {
                kind: "controller",
                since: Math.floor(simulatedNow / 1_000),
                retry_at: null,
                retries: 0,
                argv: ["continue", "--run", "run-verify"],
              },
            }),
          ],
        ),
      );

      let gateCompleted = false;
      const onProgressCompleted = vi.fn();
      const invoker: AfInvoker = {
        af: async (call: AfCall): Promise<AfResult> => {
          calls.push(call);
          await new Promise<void>((resolve) => {
            setTimeout(() => {
              gateCompleted = true;
              resolve();
            }, 150_000);
          });
          return { code: 0, stdout: "", stderr: "", timedOut: false };
        },
        resolveStateRoot: async () => env.dir,
      };

      const loop = new AfProgressLoop(
        {
          db,
          invoker,
          localHostId: localHost,
          onProgressCompleted,
        },
        { now: () => simulatedNow },
      );

      const first = await loop.tick();
      expect(first.startedControllerRuns).toEqual([`${env.githubProject.id}:run-verify`]);
      expect(loop.inFlightCount()).toBe(1);
      expect(calls).toHaveLength(1);
      expect(calls[0]?.argv).toEqual(["continue", "--run", "run-verify"]);
      expect(calls[0]?.cwd).toBe(env.githubProject.path);
      expect(calls[0]?.kind).toBe("write");
      expect(calls[0]?.human).toBe(false);
      expect(calls[0]?.timeoutMs).toBe(DEFAULT_CONTROLLER_TIMEOUT_MS);
      expect((calls[0]?.timeoutMs ?? 0) > 150_000).toBe(true);

      const second = await loop.tick();
      expect(second.startedControllerRuns).toEqual([]);
      expect(second.skippedRuns).toEqual([`${env.githubProject.id}:run-verify`]);
      expect(calls).toHaveLength(1);

      await vi.advanceTimersByTimeAsync(149_999);
      expect(gateCompleted).toBe(false);
      expect(loop.inFlightCount()).toBe(1);

      await vi.advanceTimersByTimeAsync(1);
      await loop.waitForInFlight();
      expect(gateCompleted).toBe(true);
      expect(loop.inFlightCount()).toBe(0);
      expect(onProgressCompleted).toHaveBeenCalledTimes(1);

      await loop.stop();
    } finally {
      vi.useRealTimers();
    }
  });

  it("progress loop af is killed by cancel (X27 desktop column) and stop aborts in-flight calls", async () => {
    const stateRoot = join(projDir, "state");
    const home = join(projDir, "home");
    const pidFile = join(projDir, "fake-af.pid");
    const fakeAfPath = join(projDir, "fake-af");
    const toolsLockPath = join(stateRoot, "tools.lock.json");

    rmSync(stateRoot, { recursive: true, force: true });
    mkdirSync(stateRoot, { recursive: true });
    mkdirSync(home, { recursive: true });
    mkdirSync(env.githubProject.path, { recursive: true });
    const writeFakeAf = (targetPidFile: string) => {
      const script = `#!/bin/sh\necho $$ > "${targetPidFile}"\nexec sleep 60\n`;
      writeFileSync(fakeAfPath, script);
      chmodSync(fakeAfPath, 0o755);
      const sha256 = createHash("sha256").update(script).digest("hex");
      writeFileSync(toolsLockPath, JSON.stringify({ schema: 1, af: { path: fakeAfPath, sha256 } }));
    };
    writeFakeAf(pidFile);
    markLoginShellPathApplied();

    const realInvoker = createAfInvoker({
      home,
      stateRoot,
      isLoginShellApplied: () => true,
      killGraceMs: 200,
    });

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-x27")],
        [
          makeRun("run-x27", {
            waiting: {
              kind: "controller",
              since: Math.floor(simulatedNow / 1_000),
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-x27"],
            },
          }),
        ],
      ),
    );

    const loop = new AfProgressLoop(
      {
        db,
        invoker: realInvoker,
        localHostId: localHost,
      },
      { now: () => simulatedNow },
    );

    const res1 = await loop.tick();
    expect(res1.startedControllerRuns).toEqual([`${env.githubProject.id}:run-x27`]);

    await vi.waitFor(() => expect(existsSync(pidFile)).toBe(true), { timeout: 5_000 });
    const childPid = Number(readFileSync(pidFile, "utf8").trim());
    expect(Number.isInteger(childPid) && childPid > 1).toBe(true);
    expect(isPidAlive(childPid)).toBe(true);

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-x27", { card_state: "ABORTING" })],
        [
          makeRun("run-x27", {
            desired: "aborted",
            intent_pending: true,
            card_state: "ABORTING",
            waiting: {
              kind: "controller",
              since: Math.floor(simulatedNow / 1_000),
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-x27"],
            },
          }),
        ],
      ),
    );
    process.kill(childPid, "SIGKILL");
    await loop.waitForInFlight();
    expect(loop.inFlightCount()).toBe(0);
    expect(isPidAlive(childPid)).toBe(false);

    const res2 = await loop.tick();
    expect(res2.startedControllerRuns).toEqual([]);
    expect(loop.inFlightCount()).toBe(0);

    const pidFile2 = join(projDir, "fake-af-stop.pid");
    writeFakeAf(pidFile2);
    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-stop")],
        [
          makeRun("run-stop", {
            waiting: {
              kind: "controller",
              since: Math.floor(simulatedNow / 1_000),
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-stop"],
            },
          }),
        ],
      ),
    );
    await loop.tick();
    await vi.waitFor(() => expect(existsSync(pidFile2)).toBe(true), { timeout: 5_000 });
    const stopPid = Number(readFileSync(pidFile2, "utf8").trim());
    await loop.stop();
    await vi.waitFor(() => expect(isPidAlive(stopPid)).toBe(false), { timeout: 5_000 });
  });

  it("progress loop runs fan out verbatim via waiting.argv and rejects disallowed verbs", async () => {
    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-fanout"), makeCard("run-badverb")],
        [
          makeRun("run-fanout", {
            waiting: {
              kind: "controller",
              since: Math.floor(simulatedNow / 1_000),
              retry_at: null,
              retries: 0,
              argv: ["run-tasks", "--run", "run-fanout", "--provider", "claude"],
            },
          }),
          makeRun("run-badverb", {
            waiting: {
              kind: "controller",
              since: Math.floor(simulatedNow / 1_000),
              retry_at: null,
              retries: 0,
              argv: ["abort", "--run", "run-badverb"],
            },
          }),
        ],
      ),
    );

    const invoker: AfInvoker = {
      af: async (call: AfCall): Promise<AfResult> => {
        calls.push(call);
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    const loop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );

    const res = await loop.tick();
    await loop.waitForInFlight();

    expect(res.startedControllerRuns).toEqual([`${env.githubProject.id}:run-fanout`]);
    expect(res.skippedRuns).toEqual([`${env.githubProject.id}:run-badverb`]);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv).toEqual(["run-tasks", "--run", "run-fanout", "--provider", "claude"]);
    expect(calls[0]?.human).toBe(false);
    expect(calls[0]?.cwd).toBe(env.githubProject.path);
  });

  it("wait deadline raises computed inbox items for provider_backoff, ci, and worker turn, honoring host settings and B-off", async () => {
    const startSec = Math.floor(simulatedNow / 1_000);
    const workerStartedIso = new Date(simulatedNow).toISOString();

    env.db.db
      .insert(sessions)
      .values({
        id: "sess-worker-turn",
        projectId: env.githubProject.id,
        role: "agent",
        status: "running",
        cwd: env.githubProject.path,
        provider: "claude",
        autonomy: "supervised",
        startedBy: { kind: "user" },
        purpose: "work",
        workKey: "card:run-worker",
        scope: { projectId: env.githubProject.id },
        afRun: "run-worker",
        createdAt: workerStartedIso,
        updatedAt: workerStartedIso,
      })
      .run();
    env.db.db
      .insert(turns)
      .values({
        id: "turn-1",
        threadId: "thread-1",
        sessionId: "sess-worker-turn",
        status: "running",
        startedAt: workerStartedIso,
      })
      .run();

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [
          makeCard("run-backoff", { card_state: "IDLE" }),
          makeCard("run-ci", { card_state: "IDLE" }),
          makeCard("run-worker", { card_state: "WORKING" }),
        ],
        [
          makeRun("run-backoff", {
            waiting: {
              kind: "provider_backoff",
              since: startSec,
              retry_at: startSec + 7_200,
              retries: 1,
              argv: null,
            },
          }),
          makeRun("run-ci", {
            waiting: {
              kind: "ci",
              since: startSec,
              retry_at: null,
              retries: 0,
              argv: null,
            },
          }),
          makeRun("run-worker", {
            card_state: "WORKING",
            worktree: env.githubProject.path,
            waiting: {
              kind: "none",
              since: 0,
              retry_at: null,
              retries: 0,
              argv: null,
            },
          }),
        ],
      ),
    );

    const settingsStore = new SettingsStore(join(env.dir, "settings.json"));
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };
    const runtime = createAfRuntime({
      db,
      invoker,
      runner: {} as RunnerPort,
      tokens: {} as McpTokenStore,
      launcher: { sessionOptions: () => ({}) } as unknown as SessionLauncher,
      localHostId: localHost,
      settings: settingsStore,
      getRunningWorkerTurnStartedAt: (projectId, run) =>
        env.repo.runningAfWorkerTurnStartedAt(projectId, run),
      now: () => simulatedNow,
    });
    const loop = runtime.progressLoop;

    simulatedNow = startSec * 1_000 + 29 * 60_000 + 59_000;
    expect(getWaitDeadlineInboxItems(loop, db, simulatedNow)).toEqual([]);

    simulatedNow = startSec * 1_000 + 30 * 60_000;
    const at30m = computeAfInboxItems(
      db,
      { status: "open" },
      { progressLoop: loop, now: simulatedNow },
    );
    expect(at30m.map((i) => i.id).sort()).toEqual([
      `af:${env.githubProject.id}:card:run-backoff:run-backoff:wait_deadline:provider_backoff`,
      `af:${env.githubProject.id}:card:run-worker:run-worker:wait_deadline:worker_turn`,
    ]);
    for (const item of at30m) {
      expect(InboxItem.safeParse(item).success).toBe(true);
    }
    expect(env.inbox.list()).toEqual([]);

    simulatedNow = startSec * 1_000 + 60 * 60_000;
    const at60m = getWaitDeadlineInboxItems(loop, db, simulatedNow);
    expect(at60m.map((i) => i.id).sort()).toEqual([
      `af:${env.githubProject.id}:card:run-backoff:run-backoff:wait_deadline:provider_backoff`,
      `af:${env.githubProject.id}:card:run-ci:run-ci:wait_deadline:ci`,
      `af:${env.githubProject.id}:card:run-worker:run-worker:wait_deadline:worker_turn`,
    ]);

    settingsStore.update({
      af: {
        progress: {
          providerBackoffDeadlineMs: 120 * 60_000,
          ciDeadlineMs: 0,
          workerTurnDeadlineMs: 120 * 60_000,
        },
      },
    });
    expect(getWaitDeadlineInboxItems(loop, db, simulatedNow)).toEqual([]);

    settingsStore.update({
      af: {
        progress: {
          providerBackoffDeadlineMs: 30 * 60_000,
          ciDeadlineMs: 60 * 60_000,
          workerTurnDeadlineMs: 30 * 60_000,
        },
      },
    });
    const prevBOff = process.env.AFDESK_B_OFF;
    process.env.AFDESK_B_OFF = "1";
    try {
      expect(getWaitDeadlineInboxItems(loop, db, simulatedNow)).toEqual([]);
    } finally {
      if (prevBOff === undefined) delete process.env.AFDESK_B_OFF;
      else process.env.AFDESK_B_OFF = prevBOff;
    }

    await runtime.stop();
  });

  it("retry cap fires once per retry_at up to ledger retries limit, survives restart, and honors B-off", async () => {
    const t0 = Math.floor(simulatedNow / 1_000);
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    const setBackoff = (retries: number, since: number, retryAt: number) => {
      db.applySnapshot(
        makeSnapshot(
          env.githubProject,
          [makeCard("run-retry")],
          [
            makeRun("run-retry", {
              waiting: {
                kind: "provider_backoff",
                since,
                retry_at: retryAt,
                retries,
                argv: null,
              },
            }),
          ],
        ),
      );
    };

    const loop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );

    setBackoff(0, t0, t0 + 30);
    simulatedNow = (t0 + 29) * 1_000;
    expect((await loop.tick()).startedRetryRuns).toEqual([]);
    expect(calls).toHaveLength(0);

    simulatedNow = (t0 + 30) * 1_000;
    expect((await loop.tick()).startedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
    await loop.waitForInFlight();
    expect(calls).toHaveLength(1);
    expect(calls[0]?.argv).toEqual(["continue", "--run", "run-retry"]);
    expect(calls[0]?.human).toBe(false);

    expect((await loop.tick()).startedRetryRuns).toEqual([]);
    expect(calls).toHaveLength(1);

    setBackoff(1, t0 + 31, t0 + 60);
    simulatedNow = (t0 + 60) * 1_000;
    expect((await loop.tick()).startedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
    await loop.waitForInFlight();
    expect(calls).toHaveLength(2);

    setBackoff(2, t0 + 61, t0 + 90);
    simulatedNow = (t0 + 90) * 1_000;
    expect((await loop.tick()).startedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
    await loop.waitForInFlight();
    expect(calls).toHaveLength(3);

    setBackoff(3, t0 + 91, t0 + 120);
    simulatedNow = (t0 + 120) * 1_000;
    const capped = await loop.tick();
    expect(capped.startedRetryRuns).toEqual([]);
    expect(capped.cappedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
    expect(calls).toHaveLength(3);

    const restartedLoop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );
    const afterRestart = await restartedLoop.tick();
    expect(afterRestart.startedRetryRuns).toEqual([]);
    expect(afterRestart.cappedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
    const capItems = getWaitDeadlineInboxItems(restartedLoop, db, simulatedNow);
    expect(capItems).toHaveLength(1);
    expect(capItems[0]?.id).toBe(
      `af:${env.githubProject.id}:card:run-retry:run-retry:wait_deadline:retry_cap`,
    );

    const prevBOff = process.env.AFDESK_B_OFF;
    process.env.AFDESK_B_OFF = "1";
    try {
      const unblocked = await restartedLoop.tick();
      await restartedLoop.waitForInFlight();
      expect(unblocked.startedRetryRuns).toEqual([`${env.githubProject.id}:run-retry`]);
      expect(calls).toHaveLength(4);
    } finally {
      if (prevBOff === undefined) delete process.env.AFDESK_B_OFF;
      else process.env.AFDESK_B_OFF = prevBOff;
    }
  });

  it("caps do not deadlock: capped run exposes abort action, sibling runs progress, and recovery clears cap", async () => {
    const t0 = Math.floor(simulatedNow / 1_000);
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [
          makeCard("run-capped"),
          makeCard("run-sibling"),
          makeCard("run-remote", { host: "other-desktop" }),
        ],
        [
          makeRun("run-capped", {
            waiting: {
              kind: "provider_backoff",
              since: t0 - 2_000,
              retry_at: t0 - 10,
              retries: 3,
              argv: null,
            },
          }),
          makeRun("run-sibling", {
            waiting: {
              kind: "controller",
              since: t0,
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-sibling"],
            },
          }),
          makeRun("run-remote", {
            host: "other-desktop",
            waiting: {
              kind: "controller",
              since: t0,
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-remote"],
            },
          }),
        ],
      ),
    );

    const loop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );

    const res1 = await loop.tick();
    await loop.waitForInFlight();
    expect(res1.cappedRetryRuns).toEqual([`${env.githubProject.id}:run-capped`]);
    expect(res1.startedControllerRuns).toEqual([`${env.githubProject.id}:run-sibling`]);
    expect(calls.map((c) => c.argv)).toEqual([["continue", "--run", "run-sibling"]]);

    const items = getWaitDeadlineInboxItems(loop, db, simulatedNow);
    expect(items.length).toBeGreaterThanOrEqual(1);
    const resolution = items[0]?.resolution as { af?: { op?: string; endpoint?: string } };
    expect(resolution.af?.op).toBe("abort");
    expect(resolution.af?.endpoint).toBe("/api/af/abort");

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-capped")],
        [
          makeRun("run-capped", {
            waiting: {
              kind: "controller",
              since: t0 + 10,
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-capped"],
            },
          }),
        ],
      ),
    );

    calls = [];
    const res2 = await loop.tick();
    await loop.waitForInFlight();
    expect(res2.startedControllerRuns).toEqual([`${env.githubProject.id}:run-capped`]);
    expect(calls.map((c) => c.argv)).toEqual([["continue", "--run", "run-capped"]]);
    expect(getWaitDeadlineInboxItems(loop, db, simulatedNow)).toEqual([]);
  });

  it("fails closed for host-owned runs when localHostId is unavailable while allowing terminal runs", async () => {
    const t0 = Math.floor(simulatedNow / 1_000);
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [
          makeCard("run-other-host", { host: "other-desktop" }),
          makeCard("run-terminal", { host: null }),
        ],
        [
          makeRun("run-other-host", {
            host: "other-desktop",
            waiting: {
              kind: "controller",
              since: t0,
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-other-host"],
            },
          }),
          makeRun("run-terminal", {
            host: null,
            waiting: {
              kind: "controller",
              since: t0,
              retry_at: null,
              retries: 0,
              argv: ["continue", "--run", "run-terminal"],
            },
          }),
        ],
      ),
    );

    const loop = new AfProgressLoop(
      {
        db,
        invoker,
        localHostId: async () => null,
      },
      { now: () => simulatedNow },
    );

    const res = await loop.tick();
    await loop.waitForInFlight();
    expect(res.startedControllerRuns).toEqual([`${env.githubProject.id}:run-terminal`]);
    expect(calls.map((c) => c.argv)).toEqual([["continue", "--run", "run-terminal"]]);
  });

  it("ignores stale running turns from stopped prior sessions when computing worker_turn deadline", async () => {
    const startSec = Math.floor(simulatedNow / 1_000);
    const invoker: AfInvoker = {
      af: async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
      resolveStateRoot: async () => env.dir,
    };

    const staleStartedAt = new Date(startSec * 1_000 - 45 * 60_000).toISOString();
    const endedAt = new Date(startSec * 1_000 - 40 * 60_000).toISOString();
    const freshStartedAt = new Date(startSec * 1_000 - 5 * 60_000).toISOString();

    env.db.db
      .insert(sessions)
      .values({
        id: "sess-stale-stopped",
        projectId: env.githubProject.id,
        role: "agent",
        status: "stopped",
        cwd: env.githubProject.path,
        provider: "claude",
        autonomy: "supervised",
        startedBy: { kind: "user" },
        purpose: "work",
        workKey: "card:run-reattached",
        scope: { projectId: env.githubProject.id },
        afRun: "run-reattached",
        createdAt: staleStartedAt,
        updatedAt: endedAt,
        endedAt,
      })
      .run();
    env.db.db
      .insert(turns)
      .values({
        id: "turn-stale",
        threadId: "thread-stale",
        sessionId: "sess-stale-stopped",
        status: "running",
        startedAt: staleStartedAt,
      })
      .run();

    env.db.db
      .insert(sessions)
      .values({
        id: "sess-live-reattached",
        projectId: env.githubProject.id,
        role: "agent",
        status: "running",
        cwd: env.githubProject.path,
        provider: "claude",
        autonomy: "supervised",
        startedBy: { kind: "user" },
        purpose: "work",
        workKey: "card:run-reattached",
        scope: { projectId: env.githubProject.id },
        afRun: "run-reattached",
        createdAt: freshStartedAt,
        updatedAt: freshStartedAt,
      })
      .run();
    env.db.db
      .insert(turns)
      .values({
        id: "turn-fresh",
        threadId: "thread-fresh",
        sessionId: "sess-live-reattached",
        status: "running",
        startedAt: freshStartedAt,
      })
      .run();

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-reattached", { card_state: "WORKING" })],
        [
          makeRun("run-reattached", {
            card_state: "WORKING",
            worktree: env.githubProject.path,
            waiting: { kind: "none", since: startSec, retry_at: null, retries: 0, argv: null },
          }),
        ],
      ),
    );

    const loop = new AfProgressLoop(
      {
        db,
        invoker,
        localHostId: localHost,
        getRunningWorkerTurnStartedAt: (projectId, run) =>
          env.repo.runningAfWorkerTurnStartedAt(projectId, run),
      },
      { now: () => simulatedNow },
    );

    expect(env.repo.runningAfWorkerTurnStartedAt(env.githubProject.id, "run-reattached")).toBe(
      Date.parse(freshStartedAt),
    );
    expect(getWaitDeadlineInboxItems(loop, db, startSec * 1_000)).toEqual([]);

    const after30mOfFresh = Date.parse(freshStartedAt) + 30 * 60_000;
    expect(getWaitDeadlineInboxItems(loop, db, after30mOfFresh).map((i) => i.id)).toEqual([
      `af:${env.githubProject.id}:card:run-reattached:run-reattached:wait_deadline:worker_turn`,
    ]);
  });

  it("retries provider_backoff on next tick after busy (exit code 3) and suppresses after exit code 0", async () => {
    const t0 = Math.floor(simulatedNow / 1_000);
    const exitCodes = [3, 0];
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        const code = exitCodes.shift() ?? 0;
        return { code, stdout: "", stderr: code === 3 ? "busy" : "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    db.applySnapshot(
      makeSnapshot(
        env.githubProject,
        [makeCard("run-busy-retry")],
        [
          makeRun("run-busy-retry", {
            waiting: {
              kind: "provider_backoff",
              since: t0,
              retry_at: t0 + 10,
              retries: 0,
              argv: null,
            },
          }),
        ],
      ),
    );

    const loop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );

    simulatedNow = (t0 + 10) * 1_000;
    const first = await loop.tick();
    await loop.waitForInFlight();
    expect(first.startedRetryRuns).toEqual([`${env.githubProject.id}:run-busy-retry`]);
    expect(calls).toHaveLength(1);

    const second = await loop.tick();
    await loop.waitForInFlight();
    expect(second.startedRetryRuns).toEqual([`${env.githubProject.id}:run-busy-retry`]);
    expect(calls).toHaveLength(2);

    const third = await loop.tick();
    await loop.waitForInFlight();
    expect(third.startedRetryRuns).toEqual([]);
    expect(calls).toHaveLength(2);
  });

  it("suppresses controller re-launch on non-zero non-3 exit until waiting.since changes while retrying on busy (3)", async () => {
    const t0 = Math.floor(simulatedNow / 1_000);
    const exitCodes = [3, 2, 0];
    const invoker: AfInvoker = {
      af: async (call) => {
        calls.push(call);
        const code = exitCodes.shift() ?? 0;
        return { code, stdout: "", stderr: code === 2 ? "on_hold" : "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };

    const setController = (since: number) => {
      db.applySnapshot(
        makeSnapshot(
          env.githubProject,
          [makeCard("run-ctrl-backoff")],
          [
            makeRun("run-ctrl-backoff", {
              waiting: {
                kind: "controller",
                since,
                retry_at: null,
                retries: 0,
                argv: ["continue", "--run", "run-ctrl-backoff"],
              },
            }),
          ],
        ),
      );
    };

    setController(t0);
    const loop = new AfProgressLoop(
      { db, invoker, localHostId: localHost },
      { now: () => simulatedNow },
    );

    const first = await loop.tick();
    await loop.waitForInFlight();
    expect(first.startedControllerRuns).toEqual([`${env.githubProject.id}:run-ctrl-backoff`]);
    expect(calls).toHaveLength(1);

    const afterBusy = await loop.tick();
    await loop.waitForInFlight();
    expect(afterBusy.startedControllerRuns).toEqual([`${env.githubProject.id}:run-ctrl-backoff`]);
    expect(calls).toHaveLength(2);

    const suppressed = await loop.tick();
    await loop.waitForInFlight();
    expect(suppressed.startedControllerRuns).toEqual([]);
    expect(suppressed.skippedRuns).toEqual([`${env.githubProject.id}:run-ctrl-backoff`]);
    expect(calls).toHaveLength(2);

    setController(t0 + 10);
    const afterSinceChanged = await loop.tick();
    await loop.waitForInFlight();
    expect(afterSinceChanged.startedControllerRuns).toEqual([
      `${env.githubProject.id}:run-ctrl-backoff`,
    ]);
    expect(calls).toHaveLength(3);
  });
});
