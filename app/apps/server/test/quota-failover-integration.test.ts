import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  agentEventToNewEvent,
  defaultSettings,
  type ErrorInfo,
  type ProviderAccount,
  type ProviderCapabilities,
  type RunnerCommandOf,
  type Session,
  type Settings,
} from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfProgressLoop } from "../src/af/progress-loop";
import { type AfBoardAllSnapshot, ProjectionDb } from "../src/af/projection-db";
import { AF_ROUTES } from "../src/af/routes-table";
import { createRunnerBotModelExecutor } from "../src/bots/runtime/bot-live-run";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { RunnerCommandError } from "../src/runner/client";
import { InboxService } from "../src/services/inbox-service";
import { QuotaCooldownRegistry } from "../src/services/routing/quota-cooldown";
import { QuotaFailoverCoordinator } from "../src/services/routing/quota-failover";
import type { RunnerPort } from "../src/services/runner-port";
import { AutoRetry } from "../src/services/sessions/auto-retry";
import { SessionRepo } from "../src/services/sessions/repo";
import { sampleSession } from "./helpers";

const tempDirs: string[] = [];

afterEach(() => {
  delete process.env.AFDESK_B_OFF;
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeCaps(): ProviderCapabilities {
  return {
    resume: true,
    steer: false,
    interrupt: true,
    approvals: true,
    userQuestions: false,
    subagents: false,
    rollback: false,
    fork: false,
    images: false,
    planMode: false,
    reasoningEffort: false,
    mcp: true,
    skills: false,
    oneShot: true,
  };
}

function makeAccount(
  id: string,
  providerKind: ProviderAccount["providerKind"],
  label: string,
  priority: number,
): ProviderAccount {
  const ts = "2026-11-27T00:00:00.000Z";
  return {
    id,
    providerKind,
    label,
    authMode: "api_key",
    profileIsolation: "isolated_dir",
    profileDir: `/tmp/synthetic/${id}`,
    vaultSecretRef: `vault:provider-account.${id}.apiKey`,
    endpointUrl: null,
    enabled: true,
    priority,
    defaultModel: `${providerKind}-model`,
    defaultEffort: null,
    createdAt: ts,
    updatedAt: ts,
    archivedAt: null,
  };
}

describe("Quota failover integration across bots, sessions, and af", () => {
  it("fails over bot runner oneShot preserving history and injecting per-account env, while respecting expectedBinding", async () => {
    const accounts = [
      makeAccount("acct_claude_p", "claude", "Claude 개인", 0),
      makeAccount("acct_claude_w", "claude", "Claude 회사", 1),
      makeAccount("acct_codex_1", "codex", "Codex #1", 2),
    ];
    const base = defaultSettings();
    const settings: Settings = {
      ...base,
      providers: {
        ...base.providers,
        autoSwitchOnLimit: true,
        failoverChain: accounts.map((a) => ({
          provider: a.providerKind,
          accountId: a.id,
          model: `${a.providerKind}-model`,
        })),
      },
    };
    const cooldowns = new QuotaCooldownRegistry();
    const events: Array<{ type: string; payload: unknown }> = [];
    const coordinator = new QuotaFailoverCoordinator({
      settings: () => settings,
      accounts: () => accounts,
      loadedProviders: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: makeCaps(),
          models: [{ id: "claude-model", label: "Claude", efforts: [], isDefault: true }],
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: makeCaps(),
          models: [{ id: "codex-model", label: "Codex", efforts: [], isDefault: true }],
        },
      ],
      rateLimitWindows: () => [],
      cooldowns,
      store: {
        append: (batch) => {
          events.push(...batch.map((b) => ({ type: b.type, payload: b.payload })));
          return [];
        },
      },
    });

    const recordedCalls: Array<RunnerCommandOf<"provider.oneShot">> = [];
    const runner: RunnerPort = {
      isConnected: () => true,
      runnerId: () => "runner-test",
      providers: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: makeCaps(),
          models: [{ id: "claude-model", label: "Claude", efforts: [], isDefault: true }],
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: makeCaps(),
          models: [{ id: "codex-model", label: "Codex", efforts: [], isDefault: true }],
        },
      ],
      mcpProxyUrl: () => null,
      waitForConnection: async () => true,
      request: vi.fn(async (cmd) => {
        if (cmd.name === "provider.oneShot") {
          recordedCalls.push(cmd);
          if (
            cmd.accountId === "acct_claude_p" ||
            (!cmd.accountId && cmd.providerId === "claude")
          ) {
            throw new RunnerCommandError("usage_limit", "p exhausted", "usage_limit");
          }
          if (cmd.accountId === "acct_claude_w") {
            throw new RunnerCommandError("usage_limit", "w exhausted", "usage_limit");
          }
          return { text: "bot-reply-from-codex" };
        }
        return {};
      }) as unknown as RunnerPort["request"],
    };

    const executor = createRunnerBotModelExecutor(runner, {
      settings: () => settings,
      quotaFailover: coordinator,
      resolveAccountEnv: async (accountId) => ({
        profileEnv: { PROFILE_TAG: accountId },
        secretEnv: { FAKE_KEY: `secret-${accountId}` },
      }),
    });
    expect(executor).toBeDefined();

    const output = await executor?.execute({
      bot: {
        botId: "bot-1",
        slug: "helper",
        name: "Helper",
        kind: "assistant",
        status: "active",
      } as never,
      binding: null,
      prompt: "Summarize work",
      history: [{ role: "user", content: "Prior context" }],
    });

    expect(output).toBe("bot-reply-from-codex");
    expect(recordedCalls.map((c) => c.accountId)).toEqual([
      "acct_claude_p",
      "acct_claude_w",
      "acct_codex_1",
    ]);
    expect(recordedCalls[0]?.profileEnv?.PROFILE_TAG).toBe("acct_claude_p");
    expect(recordedCalls[2]?.secretEnv?.FAKE_KEY).toBe("secret-acct_codex_1");
    expect(recordedCalls[2]?.messages).toEqual([{ role: "user", content: "Prior context" }]);

    await expect(
      executor?.execute({
        bot: {
          botId: "bot-1",
          slug: "helper",
          name: "Helper",
          kind: "assistant",
          status: "active",
        } as never,
        binding: {
          harness: "claude",
          model: "claude-model",
          authMode: "api_key",
          endpoint: null,
        },
        expectedBinding: {
          harness: "claude",
          providerId: "claude",
          model: "claude-model",
        },
        prompt: "Strict binding check",
      }),
    ).rejects.toThrow();
    expect(events.length).toBeGreaterThanOrEqual(2);
  });

  it("hands off non-af agent sessions on usage_limit with cycle guard while leaving af_run sessions untouched", async () => {
    const dir = makeTempDir("auto-retry-failover-");
    const db = openDatabase(join(dir, "db.sqlite"));
    const store = new EventStore(db.db);
    const repo = new SessionRepo(db.db, store);
    const inbox = new InboxService(db.db, store, () => async () => {});

    const accounts = [
      makeAccount("acct_claude_p", "claude", "Claude 개인", 0),
      makeAccount("acct_codex_1", "codex", "Codex #1", 1),
    ];
    const base = defaultSettings();
    const settings: Settings = {
      ...base,
      providers: {
        ...base.providers,
        autoSwitchOnLimit: true,
        failoverChain: accounts.map((a) => ({
          provider: a.providerKind,
          accountId: a.id,
          model: `${a.providerKind}-model`,
        })),
      },
    };
    const cooldowns = new QuotaCooldownRegistry();
    const coordinator = new QuotaFailoverCoordinator({
      settings: () => settings,
      accounts: () => accounts,
      loadedProviders: () => [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: makeCaps(),
          models: [{ id: "claude-model", label: "Claude", efforts: [], isDefault: true }],
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: makeCaps(),
          models: [{ id: "codex-model", label: "Codex", efforts: [], isDefault: true }],
        },
      ],
      rateLimitWindows: () => [],
      cooldowns,
      store,
    });

    const handoffCalls: Array<{ sessionId: string; accountId?: string; provider: string }> = [];
    const autoRetry = new AutoRetry({
      db: db.db,
      store,
      repo,
      inbox,
      settings: () => settings,
      send: async () => undefined,
      handoff: async (sessionId, req) => {
        handoffCalls.push({ sessionId, provider: req.provider, accountId: req.accountId });
        const next: Session = {
          ...sampleSession,
          id: "sess-handoff-2",
          provider: req.provider,
          accountId: req.accountId,
          projectId: "p1",
          branch: "feat/handoff",
          resumeToken: null,
        };
        repo.create(next, {
          workspaceMode: "worktree",
          workspaceFallback: null,
          forced: null,
          queuedBehind: [],
        });
        return { sessionId: next.id };
      },
      quotaFailover: coordinator,
      resolveAccountLabel: (id) => accounts.find((a) => a.id === id)?.label,
    });

    const nonAfSession: Session = {
      ...sampleSession,
      id: "sess-normal",
      projectId: "p1",
      role: "agent",
      provider: "claude",
      accountId: "acct_claude_p",
      branch: "feat/work",
      status: "starting",
    };
    repo.create(nonAfSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    const limitErr: ErrorInfo = {
      message: "Usage limit",
      kind: "usage_limit",
      retryable: true,
      retryAt: "2026-11-27T02:00:00.000Z",
    };
    store.append([
      agentEventToNewEvent("sess-normal", { type: "thread.started", thread: { id: "t-1" } }),
      agentEventToNewEvent("sess-normal", {
        type: "turn.started",
        threadId: "t-1",
        turnId: "turn-1",
      }),
      agentEventToNewEvent("sess-normal", {
        type: "turn.failed",
        threadId: "t-1",
        turnId: "turn-1",
        error: limitErr,
      }),
    ]);

    autoRetry.evaluate("sess-normal");
    await vi.waitFor(() => {
      expect(handoffCalls).toHaveLength(1);
    });
    expect(handoffCalls[0]).toEqual({
      sessionId: "sess-normal",
      provider: "codex",
      accountId: "acct_codex_1",
    });
    expect(repo.find("sess-handoff-2")?.startMeta?.failoverVisited).toEqual([
      "acct_claude_p",
      "acct_codex_1",
    ]);

    const afSession: Session = {
      ...sampleSession,
      id: "sess-af",
      projectId: "p1",
      role: "agent",
      provider: "claude",
      accountId: "acct_claude_p",
      branch: "af/run-1",
      af_run: "run-1",
      status: "starting",
    };
    repo.create(afSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    store.append([
      agentEventToNewEvent("sess-af", { type: "thread.started", thread: { id: "t-2" } }),
      agentEventToNewEvent("sess-af", {
        type: "turn.started",
        threadId: "t-2",
        turnId: "turn-2",
      }),
      agentEventToNewEvent("sess-af", {
        type: "turn.failed",
        threadId: "t-2",
        turnId: "turn-2",
        error: limitErr,
      }),
    ]);
    autoRetry.evaluate("sess-af");
    await Promise.resolve();
    expect(handoffCalls).toHaveLength(1);

    autoRetry.stop();
    db.close();
  });

  it("supports pre-af start provider switching and read-only AfProgressLoop backoff hints unless AFDESK_B_OFF=1", async () => {
    const dir = makeTempDir("af-failover-");
    const call = await AF_ROUTES.start.buildCall(
      {
        project: "p1",
        title: "Task",
        provider: "claude",
        task: "Implement fix",
      },
      {
        cwd: dir,
        homeDir: dir,
        getHostId: async () => "host-1",
        resolveStartTarget: () => ({ requestId: "req-1", origin: "card:c1" }),
        readRunActions: async () => [],
        resolvePreStartProvider: async () => "codex",
      },
    );
    expect(call.argv).toContain("codex");

    process.env.AFDESK_B_OFF = "1";
    const callBOff = await AF_ROUTES.start.buildCall(
      {
        project: "p1",
        title: "Task",
        provider: "claude",
        task: "Implement fix",
      },
      {
        cwd: dir,
        homeDir: dir,
        getHostId: async () => "host-1",
        resolveStartTarget: () => ({ requestId: "req-2", origin: "card:c2" }),
        readRunActions: async () => [],
        resolvePreStartProvider: async () => "codex",
      },
    );
    expect(callBOff.argv).toContain("claude");
    delete process.env.AFDESK_B_OFF;

    const projDb = new ProjectionDb(join(dir, "projection.db"));
    const snapshot: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: "p1",
          path: dir,
          board: {
            schema: "af-board/1",
            cards: [
              {
                key: "card:r1",
                origin: "card:r1",
                title: "Card r1",
                provider: "claude",
                host: "host-1",
                request_id: "req-r1",
                run: "r1",
                card_state: "IDLE",
              },
            ],
            runs: [
              {
                run: "r1",
                desired: "live",
                intent_pending: false,
                origin: "card:r1",
                request_id: "req-r1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "none",
                waiting: {
                  kind: "provider_backoff",
                  since: 1_700_000_000,
                  retry_at: 1_700_000_600,
                  retries: 0,
                  argv: ["continue", "--run", "r1"],
                },
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "IDLE",
                host: "host-1",
              },
            ],
          },
        },
      ],
    };
    projDb.applySnapshot(snapshot);
    const hints: Array<{ projectId: string; run: string; retryAtSec: number }> = [];
    const afCalls: unknown[] = [];
    const loop = new AfProgressLoop(
      {
        db: projDb,
        invoker: {
          af: async (c) => {
            afCalls.push(c);
            return { code: 0, stdout: "", stderr: "", timedOut: false };
          },
        },
        localHostId: "host-1",
        isProjectionReady: () => true,
        onProviderBackoffHint: (hint) => hints.push(hint),
      },
      { now: () => 1_700_000_100_000 },
    );
    await loop.tick();
    expect(hints).toEqual([{ projectId: "p1", run: "r1", retryAtSec: 1_700_000_600 }]);
    expect(afCalls).toHaveLength(0);
    projDb.close();
  });
});
