import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  InboxItem,
  type RunnerCommandName,
  type RunnerCommandOf,
  type Session,
} from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AfAttachLoop,
  type AfAttachLoopDeps,
  type AfAttachLoopOptions,
  getAttachFailedInboxItems,
} from "../../src/af/attach-loop";
import type { AfCall, AfInvoker, AfResult } from "../../src/af/invoke";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { TurnRecord } from "../../src/events/reducer/types";
import type { McpTokenStore } from "../../src/mcp/tokens";
import { RunnerCommandError } from "../../src/runner/client";
import type { Exec } from "../../src/services/exec";
import { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { planRetry } from "../../src/services/sessions/auto-retry";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { SessionRecovery } from "../../src/services/sessions/recovery";
import type { StoredStartMeta } from "../../src/services/sessions/repo";
import type { SessionService } from "../../src/services/sessions/session-service";
import { sampleSession } from "../helpers";
import { createGithubEnv, type GithubEnv } from "../support/github-env";

describe("AfAttachLoop", () => {
  let env: GithubEnv;
  let projDir: string;
  let projDb: ProjectionDb;
  let projDbPath: string;
  let runnerCalls: Array<RunnerCommandOf<RunnerCommandName>>;
  let hostedSessionIds: Set<string>;
  let mintedTokens: string[];
  let revokedTokens: Set<string>;
  let invokerCalls: AfCall[];
  let launcher: SessionLauncher;
  let fakeInvoker: AfInvoker;
  let tokens: McpTokenStore;
  let runner: RunnerPort;
  let runnerShouldThrow: Error | null;

  const localHost = "desktop-local-id-123";

  function buildSnapshot(
    cards: AfBoardAllSnapshot["projects"][0]["board"]["cards"],
    runs: AfBoardAllSnapshot["projects"][0]["board"]["runs"],
  ): AfBoardAllSnapshot {
    return {
      schema: "af-board/1",
      projects: [
        {
          id: env.githubProject.id,
          path: env.githubProject.path,
          board: {
            schema: "af-board/1",
            cards,
            runs,
          },
        },
      ],
    };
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
        ...optionsPartial,
      },
    );
  }

  beforeEach(() => {
    env = createGithubEnv();
    projDir = mkdtempSync(join(tmpdir(), "af-test-proj-"));
    projDbPath = join(projDir, "test-projection.db");
    projDb = new ProjectionDb(projDbPath);
    runnerCalls = [];
    hostedSessionIds = new Set<string>();
    mintedTokens = [];
    revokedTokens = new Set<string>();
    invokerCalls = [];
    runnerShouldThrow = null;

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
        if (runnerShouldThrow && command.name === "session.start") {
          throw runnerShouldThrow;
        }
        if (command.name === "runner.status") {
          return {
            sessions: Array.from(hostedSessionIds).map((id) => ({ sessionId: id })),
          };
        }
        if (command.name === "session.start") {
          hostedSessionIds.add(command.sessionId);
          return { resumeToken: `resume-${command.sessionId}` };
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    tokens = {
      mint: () => {
        const tok = `mcp-token-${mintedTokens.length + 1}`;
        mintedTokens.push(tok);
        return tok;
      },
      revokeSession: (_sessionId: string, tok?: string) => {
        if (tok) revokedTokens.add(tok);
      },
      revoke: (tok: string) => {
        revokedTokens.add(tok);
      },
    } as unknown as McpTokenStore;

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
      expect(startCmd.input).toBeUndefined();
      expect(startCmd.providerId).toBe("claude");
      expect(startCmd.options.afScope).toBeDefined();
      expect(startCmd.options.afScope?.run).toBe("run-1");
      expect(startCmd.options.afScope?.task).toBe("t1");
      expect(startCmd.options.afScope?.attempt).toBe(1);
      expect(startCmd.options.afScope?.afPath).toBe("/opt/af/bin/af");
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

    const wipedLauncher = new SessionLauncher({
      repo: env2.repo,
      projects: projectService,
      runner,
      inbox: env2.inbox,
      home: env2.dir,
      worktreesDir: join(env2.dir, "wt"),
      orchestratorDir: join(env2.dir, "orchestrator"),
      tokens,
    });

    const loop = createLoop({
      launcher: wipedLauncher,
      repo: env2.repo,
    });

    expect(env2.repo.list()).toEqual([]);
    expect(projectService.list()).toEqual([]);
    expect(() => projectService.get(env.githubProject.id)).toThrow();

    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-wipe`]);
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();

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

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-live`]);

    const continueAfterRestart = vi.fn(async () => {});
    const sessionRecovery = new SessionRecovery({
      repo: env.repo,
      sessions: {
        launching: new Map<string, Promise<void>>(),
        isDelivering: () => false,
        continueAfterRestart,
        sessionsWithQueuedMessages: () => [],
        releaseOutboxes: () => undefined,
      } as unknown as SessionService,
      launcher: { fail: () => {} } as unknown as SessionLauncher,
      runner,
    });

    await sessionRecovery.onRunnerReady();
    expect(continueAfterRestart).not.toHaveBeenCalled();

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
    const afDecision = planRetry(afSession, [turnRecord], {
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
    await sessionRecovery.onRunnerReady();
    expect(continueAfterRestart).toHaveBeenCalledWith("sess-regular-cutoff", expect.any(String));
  });

  it("no continue string", async () => {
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
    expect(startCmd).toBeDefined();
    if (startCmd && startCmd.name === "session.start") {
      expect(startCmd.input).toBeUndefined();
    }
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
    const worktreePath = join(env.dir, "int-run-refused");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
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
    expect(token1).toContain("Bearer mcp-token-1");

    hostedSessionIds.clear();
    const sessionId1 = (start1 as { sessionId: string }).sessionId;
    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessionId1,
      state: "exited",
      exitCode: 0,
      reason: "ended",
    });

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
    expect(token2).toContain("Bearer mcp-token-2");
    expect(token1).not.toBe(token2);
    expect(revokedTokens.has("mcp-token-1")).toBe(true);
  });

  it("fast exit backs off and exposes valid attach_failed inbox items", async () => {
    const worktreePath = join(env.dir, "int-run-fastexit");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-fast",
            origin: "card:c-fast",
            title: "Task Fast",
            provider: "claude",
            host: localHost,
            request_id: "req-fast",
            run: "run-fast",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-fast",
            desired: "live",
            intent_pending: false,
            origin: "card:c-fast",
            request_id: "req-fast",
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
        maxFastExits: 3,
        backoffMs: 300_000,
      },
    );

    for (let i = 1; i <= 3; i++) {
      runnerCalls = [];
      const tickRes = await loop.tick();
      expect(tickRes.attachedCardKeys).toHaveLength(1);
      const startCmd = runnerCalls.find((c) => c.name === "session.start");
      expect(startCmd).toBeDefined();
      const sessId = (startCmd as { sessionId: string }).sessionId;
      hostedSessionIds.clear();
      loop.handleProcessEvent({
        kind: "session.process",
        sessionId: sessId,
        state: "exited",
        exitCode: 1,
        error: { message: "Segmentation fault in worker" },
        reason: "ended",
      });
    }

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
    expect(item.body).toContain("exit code 1");
    expect(item.body).toContain("Segmentation fault in worker");

    const parsed = InboxItem.safeParse(item);
    expect(parsed.success).toBe(true);

    const futureTime = Date.now() + 300_001;
    expect(loop.isBackedOff(`${env.githubProject.id}:card:c-fast`, futureTime)).toBe(false);

    const futureInbox = getAttachFailedInboxItems(loop, projDb, localHost, futureTime);
    expect(futureInbox).toHaveLength(0);
  });

  it("disable proof: healthy run duration resets fast exit counter and avoids backoff", async () => {
    const worktreePath = join(env.dir, "int-run-healthy");
    mkdirSync(worktreePath, { recursive: true });

    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "card:c-healthy",
            origin: "card:c-healthy",
            title: "Task Healthy",
            provider: "claude",
            host: localHost,
            request_id: "req-healthy",
            run: "run-healthy",
            card_state: "IDLE",
          },
        ],
        [
          {
            run: "run-healthy",
            desired: "live",
            intent_pending: false,
            origin: "card:c-healthy",
            request_id: "req-healthy",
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
        fastExitThresholdMs: 50,
        maxFastExits: 2,
      },
    );

    await loop.tick();
    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    const sessId = (startCmd as { sessionId: string }).sessionId;
    hostedSessionIds.clear();

    await new Promise((r) => setTimeout(r, 60));

    loop.handleProcessEvent({
      kind: "session.process",
      sessionId: sessId,
      state: "exited",
      exitCode: 0,
      reason: "ended",
    });

    expect(loop.getBackoffStates()).toHaveLength(0);
    expect(loop.isBackedOff(`${env.githubProject.id}:card:c-healthy`)).toBe(false);
  });

  it("transient runner failure does not count toward fast exit backoff", async () => {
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

    runnerShouldThrow = new RunnerCommandError("runner_unavailable", "runner disconnected");

    const loop = createLoop();
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([]);
    expect(res.skippedCardKeys).toEqual([`${env.githubProject.id}:card:c-transient`]);
    expect(loop.getBackoffStates()).toHaveLength(0);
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

  it("prunes stale backoff states when card leaves IDLE or changes host", async () => {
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
            card_state: "RUNNING",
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
            card_state: "RUNNING",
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
        updated_at: new Date().toISOString(),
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

    const loop = createLoop({}, { lockedAfPath: undefined });
    const res = await loop.tick();
    expect(res.attachedCardKeys).toEqual([`${env.githubProject.id}:card:c-lockres`]);

    const startCmd = runnerCalls.find((c) => c.name === "session.start");
    expect(startCmd).toBeDefined();
    if (startCmd && startCmd.name === "session.start") {
      expect(startCmd.options.afScope?.afPath).toBe(fakeAfBin);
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
});
