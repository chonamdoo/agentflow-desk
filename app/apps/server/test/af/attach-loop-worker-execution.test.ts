import { join } from "node:path";
import type { RunnerCommandName, RunnerCommandOf } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AfAttachLoop, getAttachFailedInboxItems } from "../../src/af/attach-loop";
import { ProjectionDb } from "../../src/af/projection-db";
import { McpTokenStore } from "../../src/mcp/tokens";
import { RunnerCommandError } from "../../src/runner/client";
import type { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { createGithubEnv, type GithubEnv } from "../support/github-env";
import { admitWorker, attachSnapshot } from "./attach-loop-fixture";

describe("AfAttachLoop worker execution", () => {
  const host = "desktop-local";
  const key = "card:c1";
  const run = "run-1";
  let env: GithubEnv;
  let db: ProjectionDb;
  let loop: AfAttachLoop;
  let hosted: Set<string>;
  let latestSession: string;
  let now: number;
  let start: (sessionId: string) => void;

  function signal(sessionId: string, state: "worker_started" | "ready" | "exited") {
    if (state === "exited") hosted.delete(sessionId);
    loop.handleProcessEvent({ kind: "session.process", sessionId, state });
  }

  beforeEach(() => {
    env = createGithubEnv();
    db = new ProjectionDb(join(env.dir, "projection.db"));
    now = 1_700_000_000_000;
    hosted = new Set();
    start = (sessionId) => signal(sessionId, "worker_started");
    db.applySnapshot(
      attachSnapshot(
        env.githubProject,
        [
          {
            key,
            run,
            host,
            origin: key,
            request_id: null,
            title: null,
            provider: "claude",
            card_state: "IDLE",
          },
        ],
        [
          {
            run,
            desired: "live",
            intent_pending: false,
            origin: key,
            request_id: null,
            card_state: "IDLE",
            worktree: env.dir,
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
          },
        ],
      ),
    );
    const runner = {
      runnerId: () => "runner",
      mcpProxyUrl: () => null,
      request: async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "runner.status") {
          return { draining: false, sessions: [...hosted].map((sessionId) => ({ sessionId })) };
        }
        if (command.name !== "session.start" || !command.options.afScope) {
          throw new Error("Expected a scoped worker start");
        }
        latestSession = command.sessionId;
        admitWorker(command.options.afScope, now);
        start(latestSession);
        hosted.add(latestSession);
        return { resumeToken: null };
      },
    } as unknown as RunnerPort;
    const tokens = new McpTokenStore(env.db.db);
    const launcher = new SessionLauncher({
      repo: env.repo,
      projects: { get: () => env.githubProject } as unknown as ProjectService,
      runner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
    });
    loop = new AfAttachLoop(
      {
        db,
        tokens,
        launcher,
        runner,
        repo: env.repo,
        stateRoot: env.dir,
        invoker: {
          af: async () => ({ code: 0, stdout: host, stderr: "", timedOut: false }),
          resolveStateRoot: async () => env.dir,
        },
      },
      {
        lockedAfPath: "/opt/af/bin/af",
        statusDir: join(env.dir, "af-status"),
        now: () => now,
      },
    );
  });

  afterEach(async () => {
    await loop.stop();
    db.close();
    await env.close();
  });

  it.each(["exit", "start rejection", "hosted worker"])(
    "resets the fast exit counter after 10 seconds of confirmed runtime (%s)",
    async (end) => {
      await loop.tick();
      signal(latestSession, "exited");
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);

      if (end === "start rejection") {
        start = (sessionId) => {
          signal(sessionId, "worker_started");
          now += 10_001;
          throw new RunnerCommandError("turn_failed", "first turn rejected");
        };
      }
      const second = await loop.tick();
      if (end !== "start rejection") {
        expect(second.attachedCardKeys).toHaveLength(1);
        now += 10_001;
        if (end === "hosted worker") {
          await loop.tick();
          expect(hosted.has(latestSession)).toBe(true);
        } else signal(latestSession, "exited");
      }
      expect(loop.getBackoffStates()).toEqual([]);
      expect(loop.isBackedOff(`${env.githubProject.id}:${key}`)).toBe(false);
    },
  );

  it.each(["reply first", "event first"])(
    "deduplicates launch rejection with process exit (%s)",
    async (order) => {
      start = (sessionId) => {
        signal(sessionId, "worker_started");
        if (order === "event first") signal(sessionId, "exited");
        throw new RunnerCommandError("open_failed", "failed after starting the process");
      };
      await loop.tick();
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
      if (order === "reply first") signal(latestSession, "exited");
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
    },
  );

  it.each(["exit", "start rejection"])(
    "ignores step-6 admission without execution (%s)",
    async (end) => {
      await loop.tick();
      signal(latestSession, "exited");
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
      const previousSession = latestSession;
      let elapsed = 0;
      start = (sessionId) => {
        signal(previousSession, "worker_started");
        signal(sessionId, "ready");
        if (end === "start rejection") {
          now += elapsed;
          throw new RunnerCommandError("open_failed", "did not exec");
        }
      };
      for (elapsed of [0, 5_000, 10_001]) {
        const tick = await loop.tick();
        expect(tick.backedOffCardKeys).toEqual([]);
        if (end === "exit") {
          now += elapsed;
          expect(tick.attachedCardKeys).toHaveLength(1);
          await loop.tick();
          signal(latestSession, "exited");
        }
        expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
        expect(getAttachFailedInboxItems(loop, db)).toEqual([]);
      }
      start = (sessionId) => signal(sessionId, "worker_started");
      expect((await loop.tick()).attachedCardKeys).toHaveLength(1);
      signal(latestSession, "exited");
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(2);
    },
  );

  it("counts a fast exit after execution starts more than 10 seconds after admission", async () => {
    await loop.tick();
    signal(latestSession, "exited");
    start = (sessionId) => {
      now += 10_001;
      signal(sessionId, "worker_started");
    };
    await loop.tick();
    signal(latestSession, "exited");
    expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(2);
  });

  it("uses worker runtime across delayed startup evidence and wall clock changes", async () => {
    let workerStartedAt = 1000;
    start = (sessionId) => {
      loop.handleProcessEvent({
        kind: "session.process",
        sessionId,
        state: "worker_started",
        workerMonotonicMs: workerStartedAt,
      });
    };
    const exit = (runtime: number) => {
      hosted.delete(latestSession);
      loop.handleProcessEvent({
        kind: "session.process",
        sessionId: latestSession,
        state: "exited",
        workerMonotonicMs: workerStartedAt + runtime,
        exitCode: 7,
        error: { code: "provider_exited", message: "Provider failed", detail: "npm worker error" },
      });
      workerStartedAt += runtime + 1000;
    };

    await loop.tick();
    now += 60_000;
    exit(500);
    expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
    await loop.tick();
    exit(11_000);
    expect(loop.getBackoffStates()).toEqual([]);

    for (let attempt = 0; attempt < 3; attempt++) {
      await loop.tick();
      now -= 1000;
      exit(500);
    }
    expect(loop.getBackoffStates()[0]).toMatchObject({
      consecutiveFastExits: 3,
      lastExitCode: 7,
      lastStderrTail: "npm worker error",
    });
    expect((await loop.tick()).backedOffCardKeys).toEqual([`${env.githubProject.id}:${key}`]);
  });
});
