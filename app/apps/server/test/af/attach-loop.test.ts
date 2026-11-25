import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  InboxItem,
  type RunnerCommandName,
  type RunnerCommandOf,
  type Session,
} from "@codeden/contracts";
import { wrapCommand } from "@codeden/providers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AfAttachLoop,
  type AfAttachLoopDeps,
  type AfAttachLoopOptions,
  getAttachFailedInboxItems,
} from "../../src/af/attach-loop";
import type { AfCall, AfInvoker, AfResult } from "../../src/af/invoke";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import { createAfRuntime } from "../../src/af/runtime";
import type { TurnRecord } from "../../src/events/reducer/types";
import { McpTokenStore } from "../../src/mcp/tokens";
import { RunnerCommandError } from "../../src/runner/client";
import type { Exec } from "../../src/services/exec";
import { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { planRetry } from "../../src/services/sessions/auto-retry";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { SessionRecovery } from "../../src/services/sessions/recovery";
import type { StoredStartMeta } from "../../src/services/sessions/repo";
import type { SessionService } from "../../src/services/sessions/session-service";
import { SettingsStore } from "../../src/settings-store";
import { sampleSession } from "../helpers";
import { createGithubEnv, type GithubEnv } from "../support/github-env";
import { admitWorker, attachSnapshot } from "./attach-loop-fixture";

describe("AfAttachLoop", () => {
  let env: GithubEnv;
  let projDir: string;
  let projDb: ProjectionDb;
  let projDbPath: string;
  let runnerCalls: Array<RunnerCommandOf<RunnerCommandName>>;
  let hostedSessionIds: Set<string>;
  let invokerCalls: AfCall[];
  let launcher: SessionLauncher;
  let fakeInvoker: AfInvoker;
  let tokens: McpTokenStore;
  let runner: RunnerPort;
  let runnerDraining: boolean;
  let runnerAdmitsWorker: boolean;
  let onSuccessfulStart: ((command: RunnerCommandOf<"session.start">) => void) | undefined;
  let onRejectedStart: ((command: RunnerCommandOf<"session.start">) => void) | undefined;
  let runnerShouldThrow: Error | null;
  let runnerStartDelayMs: number;
  let simulatedTime: number;

  const localHost = "desktop-local-id-123";

  function buildSnapshot(
    cards: AfBoardAllSnapshot["projects"][0]["board"]["cards"],
    runs: AfBoardAllSnapshot["projects"][0]["board"]["runs"],
  ): AfBoardAllSnapshot {
    return attachSnapshot(env.githubProject, cards, runs);
  }

  function createLoop(
    depsPartial: Partial<AfAttachLoopDeps> = {},
    optionsPartial: Partial<AfAttachLoopOptions> = {},
  ): AfAttachLoop {
    return new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        runner,
        tokens,
        launcher,
        repo: env.repo,
        stateRoot: env.dir,
        ...depsPartial,
      },
      {
        lockedAfPath: "/opt/af/bin/af",
        statusDir: join(env.dir, "af-status"),
        now: () => simulatedTime,
        ...optionsPartial,
      },
    );
  }

  beforeEach(() => {
    env = createGithubEnv();
    simulatedTime = 1_700_000_000_000;
    projDir = mkdtempSync(join(tmpdir(), "af-test-proj-"));
    projDbPath = join(projDir, "test-projection.db");
    projDb = new ProjectionDb(projDbPath);
    runnerCalls = [];
    hostedSessionIds = new Set<string>();
    invokerCalls = [];
    runnerDraining = false;
    runnerAdmitsWorker = false;
    onSuccessfulStart = undefined;
    onRejectedStart = undefined;
    runnerShouldThrow = null;
    runnerStartDelayMs = 0;

    runner = {
      isConnected: () => true,
      runnerId: () => "r1",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { resume: true, vendorHistory: false },
        },
        { id: "codex", displayName: "Codex", capabilities: { resume: true, vendorHistory: false } },
      ],
      mcpProxyUrl: () => "http://127.0.0.1:4000/mcp",
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        runnerCalls.push(command);
        if (command.name === "session.start") {
          simulatedTime += runnerStartDelayMs;
          const scope = command.options.afScope;
          if (runnerAdmitsWorker && scope) admitWorker(scope, simulatedTime);
        }
        if (runnerShouldThrow && command.name === "session.start") {
          onRejectedStart?.(command);
          throw runnerShouldThrow;
        }
        if (command.name === "runner.status") {
          return {
            draining: runnerDraining,
            sessions: Array.from(hostedSessionIds).map((id) => ({ sessionId: id })),
          };
        }
        if (command.name === "session.start") {
          hostedSessionIds.add(command.sessionId);
          onSuccessfulStart?.(command);
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    tokens = new McpTokenStore(env.db.db);

    launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
      } as unknown as ProjectService,
      runner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
    });

    fakeInvoker = {
      af: async (call: AfCall): Promise<AfResult> => {
        invokerCalls.push(call);
        if (call.argv[0] === "host" && call.argv[1] === "id") {
          return { code: 0, stdout: `${localHost}\n`, stderr: "", timedOut: false };
        }
        return { code: 0, stdout: "", stderr: "", timedOut: false };
      },
      resolveStateRoot: async () => env.dir,
    };
  });

  afterEach(async () => {
    await env.close();
    rmSync(projDir, { recursive: true, force: true });
  });

  it("attaches when idle and hosted here", async () => {
    const worktreePath = join(env.dir, "int-run-1");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c1",
            origin: "card:c1",
            title: "Task 1",
            provider: "claude",
            host: localHost,
            request_id: "req-1",
            run: "run-1",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-1",
            desired: "live",
            intent_pending: false,
            origin: "card:c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c1`]);
    expect(res.skippedCardKeys).toEqual([]);
    expect(res.backedOffCardKeys).toEqual([]);

    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    if (startCmd && startCmd.name === "session.start") {
      expect(startCmd.providerId).toBe("claude");
      expect(startCmd.options.autonomy).toBe("supervised");
      expect(startCmd.options.afScope).toBeDefined();
      expect(startCmd.options.afScope?.run).toBe("run-1");
      expect(startCmd.options.afScope?.task).toBe("t1");
      expect(startCmd.options.afScope?.attempt).toBe(1);
      expect(startCmd.options.afScope?.afPath).toBe("/opt/af/bin/af");

      const repoSession = env.repo.get(startCmd.sessionId);
      expect(repoSession).toBeDefined();
      expect(repoSession.status).toBe("idle");
      expect(repoSession.af_run).toBe("run-1");
      expect(repoSession.workKey).toBe("card:c1");
    }
  });

  it("not hosted here means no attach", async () => {
    const worktreePath = join(env.dir, "int-run-other");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-other",
            origin: "card:c-other",
            title: "Task Other",
            provider: "claude",
            host: "some-other-remote-host",
            request_id: "req-other",
            run: "run-other",
            card_state: "IDLE",
          },
          {
            key: "card:c-nullhost",
            origin: "card:c-nullhost",
            title: "Task Null Host",
            provider: "claude",
            host: null,
            request_id: "req-nullhost",
            run: "run-nullhost",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-other",
            desired: "live",
            intent_pending: false,
            origin: "card:c-other",
            request_id: "req-other",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
          {
            run: "run-nullhost",
            desired: "live",
            intent_pending: false,
            origin: "card:c-nullhost",
            request_id: "req-nullhost",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeUndefined();
  });

  it("survives server db wipe", async () => {
    const worktreePath = join(projDir, "int-run-wipe");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-wipe",
            origin: "card:c-wipe",
            title: "Task Wipe",
            provider: "claude",
            host: localHost,
            request_id: "req-wipe",
            run: "run-wipe",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-wipe",
            desired: "live",
            intent_pending: false,
            origin: "card:c-wipe",
            request_id: "req-wipe",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    await env.close();
    const env2 = createGithubEnv();
    env2.db.client.exec("DELETE FROM projects; DELETE FROM sessions; DELETE FROM events;");

    const projectService = new ProjectService({
      db: env2.db.db,
      store: env2.store,
      exec: (() => {}) as unknown as Exec,
      projectsDir: env2.dir,
    });

    const wipedTokens = new McpTokenStore(env2.db.db);
    const wipedLauncher = new SessionLauncher({
      repo: env2.repo,
      projects: projectService,
      runner,
      inbox: env2.inbox,
      home: env2.dir,
      worktreesDir: join(env2.dir, "wt"),
      orchestratorDir: join(env2.dir, "orchestrator"),
      tokens: wipedTokens,
    });

    const loop = createLoop({
      launcher: wipedLauncher,
      repo: env2.repo,
      tokens: wipedTokens,
    });

    expect(env2.repo.list()).toEqual([]);
    expect(projectService.list()).toEqual([]);
    expect(() => projectService.get(env.githubProject.id)).toThrow();

    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-wipe`]);
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    let tokenStr = "";
    if (startCmd && startCmd.name === "session.start") {
      const mcp = startCmd.options.mcpServers?.[0];
      if (mcp && mcp.transport === "http") {
        tokenStr = String(mcp.headers?.Authorization ?? "");
      }
    }
    const rawToken = tokenStr.replace("Bearer ", "");
    expect(wipedTokens.verify(rawToken)).toBeDefined();

    await env2.close();
  });

  it("does not touch live worker and verifies real SessionRecovery / AutoRetry guards", async () => {
    const worktreePath = join(env.dir, "int-run-live");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-live",
            origin: "card:c-live",
            title: "Task Live",
            provider: "claude",
            host: localHost,
            request_id: "req-live",
            run: "run-live",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-live",
            desired: "live",
            intent_pending: false,
            origin: "card:c-live",
            request_id: "req-live",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const startMeta: StoredStartMeta = {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    };

    env.repo.create(
      {
        ...sampleSession,
        id: "sess-live-af",
        projectId: env.githubProject.id,
        workKey: "card:c-live",
        status: "running",
        af_run: "run-live",
        afScope: {
          run: "run-live",
          task: "t1",
          attempt: 1,
          statusFile: join(env.dir, "scope.json"),
          afPath: "/opt/af/bin/af",
        },
      },
      startMeta,
    );

    hostedSessionIds.add("sess-live-af");

    const restartLoop = createLoop();
    const res = await restartLoop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-live`]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);

    env.repo.create(
      {
        ...sampleSession,
        id: "sess-af-cutoff",
        projectId: env.githubProject.id,
        workKey: "card:c-cutoff",
        status: "running",
        af_run: "run-cutoff",
        afScope: {
          run: "run-cutoff",
          task: "t1",
          attempt: 1,
          statusFile: join(env.dir, "scope-cutoff.json"),
          afPath: "/opt/af/bin/af",
        },
        resumeToken: "tok-af-cutoff",
      },
      startMeta,
    );

    env.repo.create(
      {
        ...sampleSession,
        id: "sess-regular-cutoff",
        status: "running",
        provider: "claude",
        resumeToken: "tok-normal",
        af_run: null,
        afScope: undefined,
      },
      startMeta,
    );

    const continueAfterRestart = vi.fn(async () => {});
    const failFn = vi.fn();
    const sessionRecovery = new SessionRecovery({
      repo: env.repo,
      sessions: {
        launching: new Map<string, Promise<void>>(),
        isDelivering: () => false,
        continueAfterRestart,
        sessionsWithQueuedMessages: () => [],
        releaseOutboxes: () => undefined,
      } as unknown as SessionService,
      launcher: { fail: failFn } as unknown as SessionLauncher,
      runner,
    });

    await sessionRecovery.onRunnerReady();
    expect(continueAfterRestart).toHaveBeenCalledTimes(1);
    expect(continueAfterRestart).toHaveBeenCalledWith("sess-regular-cutoff", expect.any(String));
    expect(failFn).not.toHaveBeenCalled();
    expect(env.repo.get("sess-af-cutoff")?.status).toBe("running");

    const turnRecord: TurnRecord = {
      id: "u1",
      threadId: "t1",
      sessionId: "sess-live-af",
      kind: "work",
      status: "failed",
      error: { message: "API overloaded (529)", kind: "transient", retryable: true },
      usage: null,
      startedAt: new Date().toISOString(),
      completedAt: new Date().toISOString(),
    };

    const afSession = env.repo.get("sess-live-af");
    const afDecision = planRetry({ ...afSession, status: "idle" }, [turnRecord], {
      enabled: true,
      delaysMs: [1000],
      usageMarginMs: 1000,
    });
    expect(afDecision.action).toBe("none");

    const regularSession: Session = {
      ...afSession,
      id: "sess-regular",
      af_run: null,
      afScope: undefined,
      status: "idle",
      role: "agent",
    };
    const regDecision = planRetry(regularSession, [turnRecord], {
      enabled: true,
      delaysMs: [1000],
      usageMarginMs: 1000,
    });
    expect(regDecision.action).toBe("retry");
  });

  it("starts the worker with the af entry instruction and no continue string", async () => {
    const worktreePath = join(env.dir, "int-run-nocont");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-nocont",
            origin: "card:c-nocont",
            title: "Task NoCont",
            provider: "claude",
            host: localHost,
            request_id: "req-nocont",
            run: "run-nocont",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-nocont",
            desired: "live",
            intent_pending: false,
            origin: "card:c-nocont",
            request_id: "req-nocont",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    await loop.tick();
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd?.input?.text).toContain("agent-flow entry skill");
    expect(startCmd?.input?.text).toContain("af status");
    expect(startCmd?.input?.text).not.toContain("continue");
  });

  it("approval is not skipped", async () => {
    const worktreePath = join(env.dir, "int-run-appr");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-needs-you",
            origin: "card:c-needs-you",
            title: "Needs Approval",
            provider: "claude",
            host: localHost,
            request_id: "req-appr",
            run: "run-appr",
            card_state: "NEEDS_YOU",
          },
        ],
        [
          {
            run: "run-appr",
            desired: "live",
            intent_pending: false,
            origin: "card:c-needs-you",
            request_id: "req-appr",
            attempt: { task: "t1", n: 1 },
            waiting_on: "user",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "NEEDS_YOU",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
  });

  it("not live means no attach", async () => {
    const worktreePath = join(env.dir, "int-run-notlive");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-paused",
            origin: "card:c-paused",
            title: "Paused",
            provider: "claude",
            host: localHost,
            request_id: "req-paused",
            run: "run-paused",
            card_state: "PAUSED",
          },
          {
            key: "card:c-aborting",
            origin: "card:c-aborting",
            title: "Aborting",
            provider: "claude",
            host: localHost,
            request_id: "req-aborting",
            run: "run-aborting",
            card_state: "ABORTING",
          },
          {
            key: "card:c-cancelled",
            origin: "card:c-cancelled",
            title: "Cancelled",
            provider: "claude",
            host: localHost,
            request_id: "req-cancelled",
            run: "run-cancelled",
            card_state: "CANCELLED",
          },
          {
            key: "card:c-refused",
            origin: "card:c-refused",
            title: "Refused",
            provider: "claude",
            host: localHost,
            request_id: "req-refused",
            run: "run-refused",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-paused",
            desired: "paused",
            intent_pending: false,
            origin: "card:c-paused",
            request_id: "req-paused",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "PAUSED",
            worktree: worktreePath,
          },
          {
            run: "run-aborting",
            desired: "aborted",
            intent_pending: false,
            origin: "card:c-aborting",
            request_id: "req-aborting",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "ABORTING",
            worktree: worktreePath,
          },
          {
            run: "run-cancelled",
            desired: "aborted",
            intent_pending: false,
            origin: "card:c-cancelled",
            request_id: "req-cancelled",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "CANCELLED",
            worktree: worktreePath,
          },
          {
            run: "run-refused",
            desired: "live",
            intent_pending: false,
            origin: "card:c-refused",
            request_id: "req-refused",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    runnerShouldThrow = new RunnerCommandError("scope_refused", "execution refused by af gate");

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-refused`]);
    expect(loop.getBackoffStates()).toHaveLength(0);
  });

  it("treats scope status refused file on process event as refusal without fast exit", async () => {
    const worktreePath = join(env.dir, "int-run-scoperef");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-scoperef",
            origin: "card:c-scoperef",
            title: "Scope Refused",
            provider: "claude",
            host: localHost,
            request_id: "req-scoperef",
            run: "run-scoperef",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-scoperef",
            desired: "live",
            intent_pending: false,
            origin: "card:c-scoperef",
            request_id: "req-scoperef",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    await loop.tick();
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    let tokenStr = "";
    if (startCmd && startCmd.name === "session.start") {
      const mcp = startCmd.options.mcpServers?.[0];
      if (mcp && mcp.transport === "http") {
        tokenStr = String(mcp.headers?.Authorization ?? "");
      }
    }
    const rawToken = tokenStr.replace("Bearer ", "");
    expect(tokens.verify(rawToken)).toBeDefined();

    const sessId = (startCmd as { sessionId: string }).sessionId;
    const statusFile = (startCmd as { options: { afScope?: { statusFile: string } } }).options
      .afScope?.statusFile;
    expect(statusFile).toBeDefined();
    if (statusFile) {
      writeFileSync(statusFile, JSON.stringify({ scope: "refused", reason: "gate closed" }));
    }

    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId,
      state: "exited",
      exitCode: 2,
      reason: "ended",
    });

    expect(loop.getBackoffStates()).toHaveLength(0);
    expect(tokens.verify(rawToken)).toBeUndefined();
  });

  it("reattach issues new token", async () => {
    const worktreePath = join(env.dir, "int-run-token");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-token",
            origin: "card:c-token",
            title: "Task Token",
            provider: "claude",
            host: localHost,
            request_id: "req-token",
            run: "run-token",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-token",
            desired: "live",
            intent_pending: false,
            origin: "card:c-token",
            request_id: "req-token",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    await loop.tick();
    const start1 = runnerCalls.find((c) => c.name === "session.start");
    expect(start1).toBeDefined();
    let token1 = "";
    if (start1 && start1.name === "session.start") {
      const mcp = start1.options.mcpServers?.[0];
      if (mcp && mcp.transport === "http") {
        token1 = String(mcp.headers?.Authorization ?? "");
      }
    }
    const rawToken1 = token1.replace("Bearer ", "");
    expect(tokens.verify(rawToken1)).toBeDefined();

    hostedSessionIds.clear();
    const sessionId1 = (start1 as { sessionId: string }).sessionId;
    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessionId1,
      state: "exited",
      exitCode: 0,
      reason: "ended",
    });
    expect(tokens.verify(rawToken1)).toBeUndefined();

    runnerCalls = [];
    await loop.tick();
    const start2 = runnerCalls.find((c) => c.name === "session.start");
    expect(start2).toBeDefined();
    let token2 = "";
    if (start2 && start2.name === "session.start") {
      const mcp = start2.options.mcpServers?.[0];
      if (mcp && mcp.transport === "http") {
        token2 = String(mcp.headers?.Authorization ?? "");
      }
    }
    const rawToken2 = token2.replace("Bearer ", "");
    expect(rawToken1).not.toBe(rawToken2);
    expect(tokens.verify(rawToken2)).toBeDefined();
  });

  it("fast exit backs off and exposes valid attach_failed inbox items", async () => {
    runnerAdmitsWorker = true;
    runnerStartDelayMs = 10_001;
    const worktreePath = join(env.dir, "int-run-fastexit");
    mkdirSync(worktreePath, { recursive: true });

    const snapshot = (state: "IDLE" | "WORKING") =>
      buildSnapshot(
        [
          {
            key: "card:c-fast",
            origin: "card:c-fast",
            title: "Task Fast",
            provider: "claude",
            host: localHost,
            request_id: "req-fast-id",
            run: "run-fast",
            card_state: state,
          },
        ],
        [
          {
            run: "run-fast",
            desired: "live",
            intent_pending: false,
            origin: "card:c-fast",
            request_id: "req-fast-id",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: state,
            worktree: worktreePath,
          },
        ],
      );
    projDb.applySnapshot(snapshot("IDLE"));

    const onBackoffChanged = vi.fn();
    const loop = createLoop(
      { onBackoffChanged },
      {
        fastExitThresholdMs: 10_000,
        maxFastExits: 3,
        backoffMs: 300_000,
      },
    );

    const confirmWorker = (command: RunnerCommandOf<"session.start">) =>
      loop.handleProcessEvent({
        kind: "session.process",
        sessionId: command.sessionId,
        state: "worker_started",
      });
    onSuccessfulStart = confirmWorker;
    const exitWorker = (sessionId: string, exitedAt = simulatedTime) => {
      hostedSessionIds.clear();
      loop.handleProcessEvent(
        {
          kind: "session.process",
          sessionId,
          state: "exited",
          exitCode: 1,
          error: { message: "Segmentation fault in worker", detail: "stderr trace tail line 42" },
          reason: "ended",
        },
        exitedAt,
      );
    };
    for (let i = 1; i <= 2; i++) {
      runnerCalls = [];
      const tickRes = await loop.tick();
      expect(tickRes.attachedCardKeys).toHaveLength(1);
      const startCmd = runnerCalls.find((c) => c.name === "session.start");
      expect(startCmd).toBeDefined();
      const sessId = (startCmd as { sessionId: string }).sessionId;
      projDb.applySnapshot(snapshot("WORKING"));
      simulatedTime += 5_000;
      await loop.tick();
      simulatedTime += 3_000;
      exitWorker(sessId);
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(i);
      projDb.applySnapshot(snapshot("IDLE"));
    }

    onSuccessfulStart = (command) => {
      confirmWorker(command);
      const exitedAt = simulatedTime + 1;
      simulatedTime += 11_000;
      exitWorker(command.sessionId, exitedAt);
      expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(3);
    };
    expect((await loop.tick()).attachedCardKeys).toHaveLength(1);
    onSuccessfulStart = undefined;

    runnerCalls = [];
    const tick4 = await loop.tick();
    expect(tick4.attachedCardKeys).toHaveLength(0);
    expect(tick4.backedOffCardKeys).toEqual([`${env.githubProject.id}:card:c-fast`]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);

    const inboxItems = getAttachFailedInboxItems(loop, projDb, localHost);
    expect(inboxItems).toHaveLength(1);
    const item = inboxItems[0];
    expect(item).toBeDefined();
    if (!item) throw new Error("item missing");
    expect(item.id).toBe(`af:${env.githubProject.id}:card:c-fast:attach_failed`);
    expect(item.kind).toBe("attach_failed");
    expect(item.attempts).toBe(3);
    expect(loop.getBackoffStates()[0]?.backoffUntil).toBe(simulatedTime + 300_000);
    expect(item.requestId).toBe("req-fast-id");
    expect(item.body).toContain("exit code 1");
    expect(item.body).toContain("stderr trace tail line 42");
    expect(onBackoffChanged).toHaveBeenCalledTimes(1);

    const parsed = InboxItem.safeParse(item);
    expect(parsed.success).toBe(true);

    const matchingQuery = getAttachFailedInboxItems(loop, projDb, localHost, undefined, {
      projectId: env.githubProject.id,
      status: "open",
    });
    expect(matchingQuery).toHaveLength(1);

    const nonMatchingQuery = getAttachFailedInboxItems(loop, projDb, localHost, undefined, {
      projectId: "other-project",
    });
    expect(nonMatchingQuery).toHaveLength(0);

    simulatedTime += 300_001;
    expect(loop.isBackedOff(`${env.githubProject.id}:card:c-fast`)).toBe(false);

    runnerCalls = [];
    const tick5 = await loop.tick();
    expect(tick5.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-fast`]);
    expect(onBackoffChanged).toHaveBeenCalledTimes(2);
    expect(getAttachFailedInboxItems(loop, projDb, localHost)).toEqual([]);
    expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(3);
  });

  it.each([
    "runner_unavailable",
    "runner.status draining",
    "session.start draining",
    "unknown_provider",
    "cwd_missing",
    "locked provider path",
    "locked provider SHA-256",
  ])("%s does not count toward fast exit backoff", async (scenario) => {
    const worktreePath = join(env.dir, "int-run-transient");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-transient",
            origin: "card:c-transient",
            title: "Task Transient",
            provider: "claude",
            host: localHost,
            request_id: "req-transient",
            run: "run-transient",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-transient",
            desired: "live",
            intent_pending: false,
            origin: "card:c-transient",
            request_id: "req-transient",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    runnerDraining = scenario === "runner.status draining";
    const lockedProviderFailure = scenario.startsWith("locked provider");
    const code = lockedProviderFailure
      ? "open_failed"
      : scenario.endsWith("draining")
        ? "draining"
        : scenario;
    runnerShouldThrow = new RunnerCommandError(code, scenario);

    const loop = createLoop();
    const cardKey = `${env.githubProject.id}:card:c-transient`;
    const crash = (command: RunnerCommandOf<"session.start">) => {
      loop.handleProcessEvent({
        kind: "session.process",
        sessionId: command.sessionId,
        state: "crashed",
        error: { code, message: scenario, kind: "setup" },
      });
    };
    const attempts = lockedProviderFailure ? 4 : 3;
    for (let i = 0; i < attempts; i++) {
      onRejectedStart = lockedProviderFailure && i % 2 === 0 ? crash : undefined;
      const result = await loop.tick();
      expect(result.attachedCardKeys).toEqual([]);
      expect(result.skippedCardKeys).toEqual(runnerDraining ? [] : [cardKey]);
      expect(result.backedOffCardKeys).toEqual([]);
      const start = runnerCalls.at(-1);
      if (lockedProviderFailure && i % 2 !== 0 && start?.name === "session.start") crash(start);
      expect(loop.getBackoffStates()).toEqual([]);
      simulatedTime += 5_000;
    }

    runnerDraining = false;
    runnerShouldThrow = null;
    runnerAdmitsWorker = true;
    expect((await loop.tick()).attachedCardKeys).toEqual([cardKey]);
    expect(loop.getBackoffStates()).toHaveLength(0);
    expect(getAttachFailedInboxItems(loop, projDb)).toEqual([]);
    expect(runnerCalls.map(({ name }) => name)).toEqual(
      scenario === "runner.status draining"
        ? ["runner.status", "runner.status", "runner.status", "runner.status", "session.start"]
        : Array.from({ length: attempts + 1 }, () => ["runner.status", "session.start"]).flat(),
    );
  });

  it("missing worktree on disk skips cleanly without calling mkdirSync", async () => {
    const nonExistentWorktree = join(env.dir, "int-run-missing-disk");

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-missing-wt",
            origin: "card:c-missing-wt",
            title: "Task Missing WT",
            provider: "claude",
            host: localHost,
            request_id: "req-missing-wt",
            run: "run-missing-wt",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-missing-wt",
            desired: "live",
            intent_pending: false,
            origin: "card:c-missing-wt",
            request_id: "req-missing-wt",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: nonExistentWorktree,
          },
        ],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-missing-wt`]);
    expect(existsSync(nonExistentWorktree)).toBe(false);
  });

  it("prunes stale backoff states when a card pauses or changes host", async () => {
    runnerAdmitsWorker = true;
    const worktreePath = join(env.dir, "int-run-prune");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-prune",
            origin: "card:c-prune",
            title: "Task Prune",
            provider: "claude",
            host: localHost,
            request_id: "req-prune",
            run: "run-prune",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-prune",
            desired: "live",
            intent_pending: false,
            origin: "card:c-prune",
            request_id: "req-prune",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop(
      {},
      {
        fastExitThresholdMs: 10_000,
        maxFastExits: 1,
        backoffMs: 300_000,
      },
    );

    await loop.tick();
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    const sessId = (startCmd as { sessionId: string }).sessionId;
    hostedSessionIds.clear();
    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId,
      state: "worker_started",
    });

    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId,
      state: "exited",
      exitCode: 1,
      reason: "ended",
    });

    expect(loop.getBackoffStates()).toHaveLength(1);

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-prune",
            origin: "card:c-prune",
            title: "Task Prune",
            provider: "claude",
            host: localHost,
            request_id: "req-prune",
            run: "run-prune",
            card_state: "PAUSED",
          },
        ],
        [
          {
            run: "run-prune",
            desired: "paused",
            intent_pending: false,
            origin: "card:c-prune",
            request_id: "req-prune",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "PAUSED",
            worktree: worktreePath,
          },
        ],
      ),
    );

    await loop.tick();
    expect(loop.getBackoffStates()).toHaveLength(0);

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-prune",
            origin: "card:c-prune",
            title: "Task Prune",
            provider: "claude",
            host: localHost,
            request_id: "req-prune",
            run: "run-prune",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-prune",
            desired: "live",
            intent_pending: false,
            origin: "card:c-prune",
            request_id: "req-prune",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    runnerCalls = [];
    await loop.tick();
    const start2 = runnerCalls.find((c) => c.name === "session.start");
    expect(start2).toBeDefined();
    const sessId2 = (start2 as { sessionId: string }).sessionId;
    hostedSessionIds.clear();
    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId2,
      state: "worker_started",
    });

    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId2,
      state: "exited",
      exitCode: 1,
      reason: "ended",
    });
    expect(loop.getBackoffStates()).toHaveLength(1);

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-prune",
            origin: "card:c-prune",
            title: "Task Prune",
            provider: "claude",
            host: "different-host-now",
            request_id: "req-prune",
            run: "run-prune",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-prune",
            desired: "live",
            intent_pending: false,
            origin: "card:c-prune",
            request_id: "req-prune",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    await loop.tick();
    expect(loop.getBackoffStates()).toHaveLength(0);
  });

  it("fail-closed when runner.status throws", async () => {
    const worktreePath = join(env.dir, "int-run-statusfail");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-statusfail",
            origin: "card:c-statusfail",
            title: "Task StatusFail",
            provider: "claude",
            host: localHost,
            request_id: "req-statusfail",
            run: "run-statusfail",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-statusfail",
            desired: "live",
            intent_pending: false,
            origin: "card:c-statusfail",
            request_id: "req-statusfail",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const failingRunner = {
      ...runner,
      request: async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "runner.status") {
          throw new RunnerCommandError("runner_unavailable", "socket closed");
        }
        return {};
      },
    } as unknown as RunnerPort;

    const loop = createLoop({
      runner: failingRunner,
    });

    const res = await loop.tick();
    expect(res.attachedCardKeys).toHaveLength(0);
    expect(res.skippedCardKeys).toHaveLength(0);
    expect(res.backedOffCardKeys).toHaveLength(0);
  });

  it("resolves locked afPath from stateRoot tools.lock.json when option not provided", async () => {
    const worktreePath = join(env.dir, "int-run-lockres");
    mkdirSync(worktreePath, { recursive: true });

    const fakeAfBin = join(env.dir, "fake-af");
    writeFileSync(fakeAfBin, "#!/bin/sh\nexit 0\n");
    chmodSync(fakeAfBin, 0o755);

    const lockPath = join(env.dir, "tools.lock.json");
    writeFileSync(
      lockPath,
      JSON.stringify({
        schema: 1,
        af: {
          path: fakeAfBin,
          sha256: "0".repeat(64),
        },
      }),
    );

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-lockres",
            origin: "card:c-lockres",
            title: "Task LockRes",
            provider: "claude",
            host: localHost,
            request_id: "req-lockres",
            run: "run-lockres",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-lockres",
            desired: "live",
            intent_pending: false,
            origin: "card:c-lockres",
            request_id: "req-lockres",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop(
      { stateRoot: undefined },
      { lockedAfPath: undefined, isLoginShellApplied: () => true },
    );
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-lockres`]);

    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    if (startCmd && startCmd.name === "session.start") {
      expect(startCmd.options.afScope?.afPath).toBe(fakeAfBin);
      expect(startCmd.options.env?.AGENT_FLOW_STATE_ROOT).toBe(env.dir);
    }
  });

  it("skips cleanly when locked afPath cannot be resolved and no option provided", async () => {
    const worktreePath = join(env.dir, "int-run-nolock");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-nolock",
            origin: "card:c-nolock",
            title: "Task NoLock",
            provider: "claude",
            host: localHost,
            request_id: "req-nolock",
            run: "run-nolock",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-nolock",
            desired: "live",
            intent_pending: false,
            origin: "card:c-nolock",
            request_id: "req-nolock",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const failingInvoker: AfInvoker = {
      af: fakeInvoker.af,
      resolveStateRoot: async () => {
        throw new Error("state root unavailable");
      },
    };

    const loop = createLoop(
      {
        invoker: failingInvoker,
        stateRoot: undefined,
      },
      {
        lockedAfPath: undefined,
      },
    );

    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
  });

  it("tickInFlight guards against concurrent execution", async () => {
    const worktreePath = join(env.dir, "int-run-concurrent");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-concurrent",
            origin: "card:c-concurrent",
            title: "Task Concurrent",
            provider: "claude",
            host: localHost,
            request_id: "req-concurrent",
            run: "run-concurrent",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-concurrent",
            desired: "live",
            intent_pending: false,
            origin: "card:c-concurrent",
            request_id: "req-concurrent",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const slowRunner = {
      ...runner,
      request: async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "session.start") {
          await new Promise((r) => setTimeout(r, 50));
          return { resumeToken: "tok-slow" };
        }
        if (command.name === "runner.status") {
          return { sessions: [] };
        }
        return {};
      },
    } as unknown as RunnerPort;

    const loop = createLoop({ runner: slowRunner });

    const [res1, res2] = await Promise.all([loop.tick(), loop.tick()]);

    const totalAttached = res1.attachedCardKeys.length + res2.attachedCardKeys.length;
    expect(totalAttached).toBe(1);
    const blockedRes = res1.attachedCardKeys.length === 0 ? res1 : res2;
    expect(blockedRes).toEqual({
      attachedCardKeys: [],
      skippedCardKeys: [],
      backedOffCardKeys: [],
    });
  });

  it("timeout preserves token, session state, and statusFile on adoption, and cleans up when unhosted", async () => {
    const worktreePath = join(env.dir, "int-run-timeout");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-timeout",
            origin: "card:c-timeout",
            title: "Task Timeout",
            provider: "claude",
            host: localHost,
            request_id: "req-timeout",
            run: "run-timeout",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-timeout",
            desired: "live",
            intent_pending: false,
            origin: "card:c-timeout",
            request_id: "req-timeout",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    let failWithTimeout = true;
    const timeoutRunner = {
      ...runner,
      request: async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "runner.status") {
          return {
            sessions: Array.from(hostedSessionIds).map((id) => ({
              sessionId: id,
              providerId: "claude",
            })),
          };
        }
        if (command.name === "session.start") {
          runnerCalls.push(command);
          if (failWithTimeout) {
            throw new RunnerCommandError("timeout", "Runner command session.start timed out");
          }
          hostedSessionIds.add(command.sessionId);
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      },
    } as unknown as RunnerPort;

    const timeoutLauncher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
      } as unknown as ProjectService,
      runner: timeoutRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
    });

    const loop = createLoop({ runner: timeoutRunner, launcher: timeoutLauncher });

    const res1 = await loop.tick();
    expect(res1.attachedCardKeys).toEqual([]);
    expect(loop.getBackoffStates()).toHaveLength(0);

    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    const sessionId = (startCmd as { sessionId: string }).sessionId;
    expect(env.repo.get(sessionId).status).toBe("starting");
    let tokenStr = "";
    if (startCmd && startCmd.name === "session.start") {
      const mcp = startCmd.options.mcpServers?.[0];
      if (mcp && mcp.transport === "http") {
        tokenStr = String(mcp.headers?.Authorization ?? "");
      }
    }
    const rawToken = tokenStr.replace("Bearer ", "");
    expect(tokens.verify(rawToken)).toBeDefined();

    const statusFile = (startCmd as { options: { afScope?: { statusFile: string } } }).options
      .afScope?.statusFile;
    expect(statusFile).toBeDefined();
    const statusFilePath = statusFile ?? "";
    if (statusFile) {
      writeFileSync(statusFile, JSON.stringify({ scope: "active", reason: "running" }));
    }
    expect(existsSync(statusFilePath)).toBe(true);

    hostedSessionIds.add(sessionId);
    runnerCalls = [];
    const res2 = await loop.tick();
    expect(res2.attachedCardKeys).toEqual([]);
    expect(runnerCalls).toHaveLength(0);
    expect(env.repo.get(sessionId).status).toBe("starting");
    expect(tokens.verify(rawToken)).toBeDefined();
    expect(existsSync(statusFilePath)).toBe(true);

    hostedSessionIds.clear();
    failWithTimeout = false;
    const res3 = await loop.tick();
    expect(env.repo.get(sessionId).status).toBe("stopped");
    expect(tokens.verify(rawToken)).toBeUndefined();
    expect(existsSync(statusFilePath)).toBe(false);
    expect(res3.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-timeout`]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(1);
  });

  it("omits task from afScope and scopeExecPrefix when projection omits task", async () => {
    const worktreePath = join(env.dir, "int-run-notask");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-notask",
            origin: "card:c-notask",
            title: "Task Omitted",
            provider: "claude",
            host: localHost,
            request_id: "req-notask",
            run: "run-notask",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-notask",
            desired: "live",
            intent_pending: false,
            origin: "card:c-notask",
            request_id: "req-notask",
            attempt: null,
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-notask`]);

    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    if (startCmd && startCmd.name === "session.start") {
      const afScope = startCmd.options.afScope;
      expect(afScope).toBeDefined();
      expect(afScope?.run).toBe("run-notask");
      expect(afScope?.task).toBeUndefined();
      expect(afScope && "task" in afScope).toBe(false);
      if (afScope) {
        expect(wrapCommand(afScope, "/usr/bin/true").args).not.toContain("--task");
      }
    }
  });

  it("skips IDLE card cleanly when card.run is missing without falling back to card.key", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-norun",
            origin: "card:c-norun",
            title: "Missing Run",
            provider: "claude",
            host: localHost,
            request_id: "req-norun",
            run: null,
            card_state: "IDLE",
          },
        ],
        [],
      ),
    );

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-norun`]);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
  });

  it("reads attach backoff host settings live through createAfRuntime and honors disabling", async () => {
    runnerAdmitsWorker = true;
    const worktreePath = join(env.dir, "int-run-settings");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-settings",
            origin: "card:c-settings",
            title: "Host Settings Backoff",
            provider: "claude",
            host: localHost,
            request_id: "req-settings",
            run: "run-settings",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-settings",
            desired: "live",
            intent_pending: false,
            origin: "card:c-settings",
            request_id: "req-settings",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const settingsStore = new SettingsStore(join(env.dir, "settings.json"));
    settingsStore.update({
      af: {
        attach: {
          fastExitThresholdMs: 2_000,
          maxFastExits: 2,
          backoffMs: 45_000,
        },
      },
    });

    const runtime = createAfRuntime({
      db: projDb,
      invoker: fakeInvoker,
      runner,
      tokens,
      launcher,
      repo: env.repo,
      stateRoot: env.dir,
      settings: settingsStore,
      lockedAfPath: "/opt/af/bin/af",
      statusDir: join(env.dir, "af-status-settings"),
      now: () => simulatedTime,
    });
    const loop = runtime.attachLoop;
    const compositeKey = `${env.githubProject.id}:card:c-settings`;

    const startAndExit = async (durationMs: number) => {
      runnerCalls = [];
      const tickRes = await loop.tick();
      expect(tickRes.attachedCardKeys).toEqual([compositeKey]);
      const startCmd = runnerCalls.find((c) => c.name === "session.start");
      expect(startCmd).toBeDefined();
      const sessionId = (startCmd as { sessionId: string }).sessionId;
      loop.handleProcessEvent(
        { kind: "session.process", sessionId, state: "worker_started" },
        simulatedTime,
      );
      simulatedTime += durationMs;
      hostedSessionIds.clear();
      loop.handleProcessEvent(
        {
          kind: "session.process",
          sessionId,
          state: "exited",
          exitCode: 1,
          reason: "ended",
        },
        simulatedTime,
      );
    };

    await startAndExit(3_000);
    expect(loop.getBackoffStates()).toEqual([]);

    await startAndExit(1_000);
    expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(1);
    expect(loop.isBackedOff(compositeKey)).toBe(false);

    await startAndExit(1_000);
    expect(loop.getBackoffStates()[0]?.consecutiveFastExits).toBe(2);
    expect(loop.getBackoffStates()[0]?.backoffUntil).toBe(simulatedTime + 45_000);
    expect(loop.isBackedOff(compositeKey)).toBe(true);
    expect(getAttachFailedInboxItems(loop, projDb, localHost)).toHaveLength(1);

    settingsStore.update({ af: { attach: { maxFastExits: 0 } } });
    expect(loop.isBackedOff(compositeKey)).toBe(false);
    expect(getAttachFailedInboxItems(loop, projDb, localHost)).toEqual([]);
    await startAndExit(500);
    expect(loop.getBackoffStates()).toEqual([]);

    settingsStore.update({ af: { attach: { maxFastExits: 1 } } });
    const prevBOff = process.env.AFDESK_B_OFF;
    process.env.AFDESK_B_OFF = "1";
    try {
      await startAndExit(500);
      expect(loop.getBackoffStates()).toEqual([]);
      expect(loop.isBackedOff(compositeKey)).toBe(false);
    } finally {
      if (prevBOff === undefined) delete process.env.AFDESK_B_OFF;
      else process.env.AFDESK_B_OFF = prevBOff;
    }

    await runtime.stop();
  });

  it("applies exponential backoff and bounded retries when sessionOptions fails without creating stopped rows or leaking tokens", async () => {
    const worktreePath = join(env.dir, "int-run-sessopts-fail");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-opt-fail",
            origin: "card:c-opt-fail",
            title: "Task OptFail",
            provider: "claude",
            host: localHost,
            request_id: "req-opt-fail",
            run: "run-opt-fail-1",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-opt-fail-1",
            desired: "live",
            intent_pending: false,
            origin: "card:c-opt-fail",
            request_id: "req-opt-fail",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );

    const mintedTokens: string[] = [];
    const origMint = tokens.mint.bind(tokens);
    vi.spyOn(tokens, "mint").mockImplementation((claims) => {
      const tok = origMint(claims);
      mintedTokens.push(tok);
      return tok;
    });

    let failSessionOptions = true;
    const origSessionOptions = launcher.sessionOptions.bind(launcher);
    const sessionOptionsSpy = vi
      .spyOn(launcher, "sessionOptions")
      .mockImplementation((session, token, afStateRoot, proxyUrl) => {
        if (failSessionOptions) {
          throw new Error("tools_lock_invalid");
        }
        return origSessionOptions(session, token, afStateRoot, proxyUrl);
      });

    const loop = createLoop(
      {},
      {
        sessionOptionsBackoffBaseMs: 1_000,
        sessionOptionsBackoffMaxMs: 4_000,
        sessionOptionsMaxRetries: 3,
      },
    );

    const compositeKey = `${env.githubProject.id}:card:c-opt-fail`;

    const t1 = await loop.tick();
    expect(t1.skippedCardKeys).toEqual([compositeKey]);
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(1);
    expect(env.repo.list()).toHaveLength(0);
    expect(tokens.verify(mintedTokens[0])).toBeUndefined();

    const immediate = await loop.tick();
    expect(immediate.backedOffCardKeys).toEqual([compositeKey]);
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(1);

    simulatedTime += 1_000;
    await loop.tick();
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(2);
    expect(tokens.verify(mintedTokens[1])).toBeUndefined();

    simulatedTime += 1_500;
    expect((await loop.tick()).backedOffCardKeys).toEqual([compositeKey]);
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(2);

    simulatedTime += 500;
    await loop.tick();
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(3);
    expect(loop.getSessionOptionsFailureStates()[0]?.permanent).toBe(true);

    simulatedTime += 600_000;
    const bounded = await loop.tick();
    expect(bounded.backedOffCardKeys).toEqual([compositeKey]);
    expect(sessionOptionsSpy).toHaveBeenCalledTimes(3);
    expect(env.repo.list()).toHaveLength(0);

    failSessionOptions = false;
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-opt-fail",
            origin: "card:c-opt-fail",
            title: "Task OptFail",
            provider: "claude",
            host: localHost,
            request_id: "req-opt-fail",
            run: "run-opt-fail-2",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-opt-fail-2",
            desired: "live",
            intent_pending: false,
            origin: "card:c-opt-fail",
            request_id: "req-opt-fail",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: worktreePath,
          },
        ],
      ),
    );
    const recovered = await loop.tick();
    expect(recovered.attachedCardKeys).toEqual([compositeKey]);
    expect(loop.getSessionOptionsFailureStates()).toEqual([]);

    await loop.stop();
  });
});
