import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { RunnerCommandName, RunnerCommandOf } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { AfAttachLoop, getAttachFailedInboxItems } from "../../src/af/attach-loop";
import type { AfCall, AfInvoker, AfResult } from "../../src/af/invoke";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { McpTokenStore } from "../../src/mcp/tokens";
import { RunnerCommandError } from "../../src/runner/client";
import type { ProjectService } from "../../src/services/projects/project-service";
import type { RunnerPort } from "../../src/services/runner-port";
import { SessionLauncher } from "../../src/services/sessions/launcher";
import { RESTART_CONTINUE_MESSAGE } from "../../src/services/sessions/recovery";
import { createGithubEnv, type GithubEnv } from "../support/github-env";

describe("AfAttachLoop", () => {
  let env: GithubEnv;
  let projDir: string;
  let projDb: ProjectionDb;
  let projDbPath: string;
  let runnerCalls: Array<RunnerCommandOf<RunnerCommandName>>;
  let hostedSessionIds: Set<string>;
  let mintedTokens: string[];
  let invokerCalls: AfCall[];
  let launcher: SessionLauncher;
  let fakeInvoker: AfInvoker;
  let tokens: McpTokenStore;
  let testTime: number;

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

  beforeEach(() => {
    env = createGithubEnv();
    testTime = 1_700_000_000_000;
    projDir = mkdtempSync(join(tmpdir(), "af-test-proj-"));
    projDbPath = join(projDir, "test-projection.db");
    projDb = new ProjectionDb(projDbPath);
    runnerCalls = [];
    hostedSessionIds = new Set<string>();
    mintedTokens = [];
    invokerCalls = [];

    const runner = {
      isConnected: () => true,
      runnerId: () => "r1",
      providers: () => [
        { id: "claude", displayName: "Claude", capabilities: { vendorHistory: false } },
        { id: "codex", displayName: "Codex", capabilities: { vendorHistory: false } },
      ],
      mcpProxyUrl: () => "http://127.0.0.1:4000/mcp",
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        runnerCalls.push(command);
        if (command.name === "runner.status") {
          return {
            sessions: Array.from(hostedSessionIds).map((id) => ({ sessionId: id })),
          };
        }
        if (command.name === "workspace.prepare") {
          return {
            cwd: command.path ?? join(env.dir, "wt", "prepared"),
            branch: null,
            created: false,
            setup: [],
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
      revokeSession: () => {},
      revoke: () => {},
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
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: join(env.dir, "int-run-1"),
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
        stateRoot: env.dir,
      },
      {
        now: () => testTime,
        statusDir: join(env.dir, "af-status"),
        lockedAfPath: "/bin/af",
      },
    );

    const result = await loop.tick();
    expect(result.attachedCardKeys).toEqual([`${env.githubProject.id}:c1`]);

    const startCall = runnerCalls.find((c) => c.name === "session.start");
    expect(startCall).toBeDefined();

    const options = (startCall as { options?: { afScope?: unknown; cwd?: string } })?.options;
    expect(options?.cwd).toBe(join(env.dir, "int-run-1"));
    expect(options?.afScope).toMatchObject({
      run: "run-1",
      task: "t1",
      attempt: 1,
      role: "worker",
      afPath: "/bin/af",
    });

    const sessions = env.repo.list();
    expect(sessions).toHaveLength(1);
    expect(sessions[0]?.af_run).toBe("run-1");
    expect(sessions[0]?.afScope?.run).toBe("run-1");
  });

  it("not hosted here means no attach", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c-no-host",
            origin: "c-no-host",
            title: "Task No Host",
            provider: "claude",
            host: null,
            request_id: "req-2",
            run: "run-2",
            card_state: "IDLE",
          },
          {
            key: "c-other-host",
            origin: "c-other-host",
            title: "Task Other Host",
            provider: "claude",
            host: "desktop-remote-999",
            request_id: "req-3",
            run: "run-3",
            card_state: "IDLE",
          },
          {
            key: "c-working",
            origin: "c-working",
            title: "Task Working",
            provider: "claude",
            host: localHost,
            request_id: "req-4",
            run: "run-4",
            card_state: "WORKING",
          },
        ],
        [
          {
            run: "run-2",
            desired: "live",
            intent_pending: false,
            origin: "c-no-host",
            request_id: "req-2",
            attempt: { task: "t2", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
          {
            run: "run-3",
            desired: "live",
            intent_pending: false,
            origin: "c-other-host",
            request_id: "req-3",
            attempt: { task: "t3", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
          {
            run: "run-4",
            desired: "live",
            intent_pending: false,
            origin: "c-working",
            request_id: "req-4",
            attempt: { task: "t4", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "WORKING",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    const result = await loop.tick();
    expect(result.attachedCardKeys).toHaveLength(0);
    expect(runnerCalls.filter((c) => c.name === "session.start")).toHaveLength(0);
    expect(env.repo.list()).toHaveLength(0);
  });

  it("survives server db wipe", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
            worktree: join(env.dir, "wt-1"),
          },
        ],
      ),
    );

    const loop1 = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );
    await loop1.tick();
    expect(env.repo.list()).toHaveLength(1);

    await env.close();
    env = createGithubEnv();
    hostedSessionIds.clear();
    runnerCalls = [];

    launcher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: (id: string) => (id === env.githubProject.id ? env.githubProject : env.localProject),
      } as unknown as ProjectService,
      runner: {
        isConnected: () => true,
        runnerId: () => "r1",
        providers: () => [
          { id: "claude", displayName: "Claude", capabilities: { vendorHistory: false } },
        ],
        mcpProxyUrl: () => "http://127.0.0.1:4000/mcp",
        waitForConnection: async () => true,
        request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
          runnerCalls.push(command);
          if (command.name === "runner.status") return { sessions: [] };
          if (command.name === "workspace.prepare")
            return { cwd: "/tmp/wt", branch: null, created: false, setup: [] };
          if (command.name === "session.start") return { resumeToken: "res-after-wipe" };
          return {};
        }) as RunnerPort["request"],
      } as unknown as RunnerPort,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
    });

    expect(env.repo.list()).toHaveLength(0);

    const loopAfterWipe = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime + 1000,
      },
    );

    const resultAfterWipe = await loopAfterWipe.tick();
    expect(resultAfterWipe.attachedCardKeys).toEqual([`${env.githubProject.id}:c1`]);
    expect(env.repo.list()).toHaveLength(1);
    expect(env.repo.list()[0]?.af_run).toBe("run-1");
  });

  it("does not touch live worker", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    await loop.tick();
    const startCallsFirst = runnerCalls.filter((c) => c.name === "session.start");
    expect(startCallsFirst).toHaveLength(1);
    const firstSessionId = startCallsFirst[0]?.sessionId;
    expect(firstSessionId).toBeDefined();
    if (firstSessionId) {
      expect(hostedSessionIds.has(firstSessionId)).toBe(true);
    }

    const result2 = await loop.tick();
    expect(result2.attachedCardKeys).toHaveLength(0);
    const startCallsSecond = runnerCalls.filter((c) => c.name === "session.start");
    expect(startCallsSecond).toHaveLength(1);
  });

  it("no continue string", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    await loop.tick();
    const startCommand = runnerCalls.find((c) => c.name === "session.start") as {
      input?: { text?: string };
    };
    expect(startCommand).toBeDefined();
    expect(startCommand.input).toBeUndefined();
    expect(JSON.stringify(startCommand)).not.toContain("continue");
    expect(JSON.stringify(startCommand)).not.toContain(RESTART_CONTINUE_MESSAGE);
  });

  it("approval is not skipped", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c-needs-approval",
            origin: "c-needs-approval",
            title: "Needs Approval",
            provider: "claude",
            host: localHost,
            request_id: "req-approval",
            run: "run-approval",
            card_state: "NEEDS_YOU",
          },
        ],
        [
          {
            run: "run-approval",
            desired: "live",
            intent_pending: false,
            origin: "c-needs-approval",
            request_id: "req-approval",
            attempt: { task: "t1", n: 1 },
            waiting_on: "human_approval",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "NEEDS_YOU",
            actions: [
              {
                op: "approve",
                label: "Approve migration",
                argv: ["continue", "--run", "run-approval", "--approve", "tok-xyz"],
              },
            ],
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    const result = await loop.tick();
    expect(result.attachedCardKeys).toHaveLength(0);

    const approvalCalls = invokerCalls.filter((c) =>
      c.argv.some((arg) => arg.includes("--approve")),
    );
    expect(approvalCalls).toHaveLength(0);
  });

  it("not live means no attach", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c-paused",
            origin: "c-paused",
            title: "Paused Task",
            provider: "claude",
            host: localHost,
            request_id: "req-p",
            run: "run-paused",
            card_state: "PAUSED",
          },
          {
            key: "c-aborting",
            origin: "c-aborting",
            title: "Aborting Task",
            provider: "claude",
            host: localHost,
            request_id: "req-a",
            run: "run-aborting",
            card_state: "ABORTING",
          },
          {
            key: "c-cancelled",
            origin: "c-cancelled",
            title: "Cancelled Task",
            provider: "claude",
            host: localHost,
            request_id: "req-c",
            run: "run-cancelled",
            card_state: "CANCELLED",
          },
        ],
        [
          {
            run: "run-paused",
            desired: "paused",
            intent_pending: false,
            origin: "c-paused",
            request_id: "req-p",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: true, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "PAUSED",
          },
          {
            run: "run-aborting",
            desired: "aborted",
            intent_pending: true,
            origin: "c-aborting",
            request_id: "req-a",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: ["worktree"], recovery: [] },
            lock: { held: false },
            card_state: "ABORTING",
          },
          {
            run: "run-cancelled",
            desired: "aborted",
            intent_pending: false,
            origin: "c-cancelled",
            request_id: "req-c",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "CANCELLED",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    const normalResult = await loop.tick();
    expect(normalResult.attachedCardKeys).toHaveLength(0);

    const statusDir = join(env.dir, "scope-gate-status");
    mkdirSync(statusDir, { recursive: true });

    const gateRefusedRunner = {
      isConnected: () => true,
      runnerId: () => "r1",
      providers: () => [
        { id: "claude", displayName: "Claude", capabilities: { vendorHistory: false } },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: (async (command: RunnerCommandOf<RunnerCommandName>) => {
        if (command.name === "runner.status") return { sessions: [] };
        if (command.name === "workspace.prepare")
          return { cwd: "/tmp", branch: null, created: false, setup: [] };
        if (command.name === "session.start") {
          throw new RunnerCommandError("scope_refused", "Gate refused execution");
        }
        return {};
      }) as RunnerPort["request"],
    } as unknown as RunnerPort;

    const gateLauncher = new SessionLauncher({
      repo: env.repo,
      projects: {
        get: () => env.githubProject,
      } as unknown as ProjectService,
      runner: gateRefusedRunner,
      inbox: env.inbox,
      home: env.dir,
      worktreesDir: join(env.dir, "wt"),
      orchestratorDir: join(env.dir, "orchestrator"),
      tokens,
    });

    const gateRefusedLoop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher: gateLauncher,
      },
      {
        now: () => testTime,
        statusDir,
        disableCardStateCheckForTest: true,
      },
    );

    const gateResult = await gateRefusedLoop.tick();
    expect(gateResult.attachedCardKeys).toHaveLength(0);

    const inboxItems = env.inbox.list();
    const runFailedItems = inboxItems.filter((i) => i.kind === "run_failed");
    expect(runFailedItems).toHaveLength(0);
  });

  it("reattach issues new token", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    await loop.tick();
    expect(mintedTokens).toHaveLength(1);
    const token1 = mintedTokens[0];

    const cardKey = `${env.githubProject.id}:c1`;
    hostedSessionIds.clear();
    loop.recordWorkerExit(cardKey, { exitCode: 0, durationMs: 20_000 });

    testTime += 30_000;
    await loop.tick();

    expect(mintedTokens).toHaveLength(2);
    const token2 = mintedTokens[1];
    expect(token2).not.toBe(token1);
  });

  it("fast exit backs off", async () => {
    const cardKey = `${env.githubProject.id}:c1`;
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
            title: "Crashing Provider Task",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        fastExitThresholdMs: 10_000,
        maxFastExits: 3,
        backoffMs: 300_000,
      },
    );

    await loop.tick();
    hostedSessionIds.clear();
    loop.recordWorkerExit(cardKey, {
      exitCode: 1,
      stderrTail: "Error: auth failed",
      durationMs: 500,
    });
    expect(loop.getBackoffState(cardKey)?.consecutiveFastExits).toBe(1);
    expect(loop.getBackoffState(cardKey)?.backoffUntil).toBeUndefined();
    expect(getAttachFailedInboxItems(loop)).toHaveLength(0);

    testTime += 1000;
    await loop.tick();
    hostedSessionIds.clear();
    loop.recordWorkerExit(cardKey, {
      exitCode: 1,
      stderrTail: "Error: auth failed",
      durationMs: 800,
    });
    expect(loop.getBackoffState(cardKey)?.consecutiveFastExits).toBe(2);
    expect(loop.getBackoffState(cardKey)?.backoffUntil).toBeUndefined();
    expect(getAttachFailedInboxItems(loop)).toHaveLength(0);

    testTime += 1000;
    await loop.tick();
    hostedSessionIds.clear();
    loop.recordWorkerExit(cardKey, {
      exitCode: 2,
      stderrTail: "Fatal: provider crash",
      durationMs: 400,
    });
    expect(loop.getBackoffState(cardKey)?.consecutiveFastExits).toBe(3);
    expect(loop.getBackoffState(cardKey)?.backoffUntil).toBe(testTime + 300_000);

    testTime += 5000;
    const fourthTickResult = await loop.tick();
    expect(fourthTickResult.attachedCardKeys).toHaveLength(0);
    expect(fourthTickResult.backedOffCardKeys).toContain(cardKey);

    const inboxItems = getAttachFailedInboxItems(loop);
    expect(inboxItems).toHaveLength(1);
    const item = inboxItems[0];
    expect(item?.kind).toBe("attach_failed");
    expect(item?.attempts).toBe(3);
    expect(item?.body).toContain("exit code 2");
    expect(item?.body).toContain("Fatal: provider crash");

    testTime += 305_000;
    const fifthTickResult = await loop.tick();
    expect(fifthTickResult.attachedCardKeys).toContain(cardKey);
  });

  it("disable proof: DB-free control-ledger lookup", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const disabledLoop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        disableControlLedgerLookupForTest: true,
      },
    );

    const disabledResult = await disabledLoop.tick();
    expect(disabledResult.attachedCardKeys).toHaveLength(0);

    const enabledLoop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        disableControlLedgerLookupForTest: false,
      },
    );

    const enabledResult = await enabledLoop.tick();
    expect(enabledResult.attachedCardKeys).toEqual([`${env.githubProject.id}:c1`]);
  });

  it("disable proof: live worker skip", async () => {
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
      },
    );

    await loop.tick();
    const calls1 = runnerCalls.filter((c) => c.name === "session.start").length;
    expect(calls1).toBe(1);

    await loop.tick();
    const calls2 = runnerCalls.filter((c) => c.name === "session.start").length;
    expect(calls2).toBe(1);

    const disabledLiveCheckLoop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        disableLiveWorkerCheckForTest: true,
      },
    );

    await disabledLiveCheckLoop.tick();
    const callsDisabled = runnerCalls.filter((c) => c.name === "session.start").length;
    expect(callsDisabled).toBe(2);
  });

  it("disable proof: gate backoff", async () => {
    const cardKey = `${env.githubProject.id}:c1`;
    projDb.applySnapshot(
      buildSnapshot(
        [
          {
            key: "c1",
            origin: "c1",
            title: "Crashing Task",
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
            origin: "c1",
            request_id: "req-1",
            attempt: { task: "t1", n: 1 },
            waiting_on: "none",
            scope: { frozen: false, leaves: [] },
            cleanup: { pending: [], recovery: [] },
            lock: { held: false },
            card_state: "IDLE",
          },
        ],
      ),
    );

    const loop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        fastExitThresholdMs: 10_000,
        maxFastExits: 3,
        backoffMs: 300_000,
      },
    );

    loop.recordWorkerExit(cardKey, { exitCode: 1, durationMs: 100 });
    loop.recordWorkerExit(cardKey, { exitCode: 1, durationMs: 100 });
    loop.recordWorkerExit(cardKey, { exitCode: 1, durationMs: 100 });

    const normalResult = await loop.tick();
    expect(normalResult.attachedCardKeys).toHaveLength(0);

    const disabledBackoffLoop = new AfAttachLoop(
      {
        db: projDb,
        invoker: fakeInvoker,
        repo: env.repo,
        launcher,
      },
      {
        now: () => testTime,
        fastExitThresholdMs: 10_000,
        maxFastExits: 3,
        backoffMs: 300_000,
        disableBackoffCheckForTest: true,
      },
    );

    const disabledResult = await disabledBackoffLoop.tick();
    expect(disabledResult.attachedCardKeys).toEqual([cardKey]);
  });
});
