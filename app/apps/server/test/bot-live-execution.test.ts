import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  BotRealtimeEvent as BotRealtimeEventType,
  ProviderCapabilities,
  ProviderInfo,
  RunnerCommandName,
  RunnerCommandOf,
  RunnerCommandResult,
} from "@codeden/contracts";
import { BotRealtimeEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import { createBotPlatformWiring, engageBotPlatformEstop } from "../src/bots/p45-wiring/adapters";
import { MemoryArtifactVault } from "../src/bots/receipts/receipt-validators";
import {
  consumeAndExecutePendingAction,
  evaluateAndGateBotToolCall,
} from "../src/bots/runtime/action-policy-gate";
import { executeBotChatTurn } from "../src/bots/runtime/bot-chat-runtime";
import {
  abortActiveBotRuns,
  BotModelExecutionError,
  type BotModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRun,
  executeBotRunLive,
  resolveTargetBot,
} from "../src/bots/runtime/bot-dispatch";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { dispatchBot } from "../src/mcp/tools/orchestrator/bots";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { createBotsRoutes } from "../src/routes/bots";
import { RunnerCommandError } from "../src/runner/client";
import type { AppServices } from "../src/services/container";
import { type RunnerPort, runnerPort, singleRunner } from "../src/services/runner-port";

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function makeCapabilities(): ProviderCapabilities {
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
  };
}

function makeProviderInfo(id: string): ProviderInfo {
  return {
    id,
    displayName: id,
    capabilities: makeCapabilities(),
    models: [{ id: `${id}-default`, label: `${id}-default`, efforts: [], isDefault: true }],
  };
}

function createFakeRunner(opts: {
  readonly providerIds: readonly string[];
  readonly onOneShot?: (req: RunnerCommandOf<"provider.oneShot">) => Promise<string>;
}): {
  readonly runner: RunnerPort;
  readonly calls: Array<RunnerCommandOf<"provider.oneShot">>;
} {
  const calls: Array<RunnerCommandOf<"provider.oneShot">> = [];
  const runner: RunnerPort = {
    isConnected: () => true,
    runnerId: () => "runner-test-1",
    providers: () => opts.providerIds.map(makeProviderInfo),
    mcpProxyUrl: () => null,
    waitForConnection: async () => true,
    request: async <N extends RunnerCommandName>(
      command: RunnerCommandOf<N>,
    ): Promise<RunnerCommandResult<N>> => {
      if (command.name === "provider.oneShot") {
        const oneShotCmd = command as RunnerCommandOf<"provider.oneShot">;
        calls.push(oneShotCmd);
        const text = opts.onOneShot
          ? await opts.onOneShot(oneShotCmd)
          : `reply:${oneShotCmd.providerId}`;
        return {
          text,
          model: oneShotCmd.model ?? `${oneShotCmd.providerId}-default`,
        } as RunnerCommandResult<N>;
      }
      throw new Error(`Unexpected runner command: ${command.name}`);
    },
  };
  return { runner, calls };
}

function createTestEnv() {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db);
  const vault = new MemoryArtifactVault();
  const eventStore = new EventStore(opened.db);
  const broadcastEvents: BotRealtimeEventType[] = [];
  const broadcaster = createBotRealtimeBroadcaster({
    hub: {
      broadcastBotEvent: (event) => {
        broadcastEvents.push(BotRealtimeEvent.parse(event));
      },
    },
    store: eventStore,
  });
  return {
    db,
    botStore,
    vault,
    broadcaster,
    broadcastEvents,
    close: () => opened.close(),
  };
}

describe("live bot model execution", () => {
  it("invokes runner provider.oneShot for L1+ bot, seals actual model output, and verifies hash chain", async () => {
    const env = createTestEnv();
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-claude-1",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-live-claude",
        slug: "live-ops",
        displayName: "Live Ops Bot",
        kind: "specialist",
        role: "ops_incident",
        soulSha256: sha256Hex("soul-live-ops"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: "bind-claude-1",
      }).bot;

      const modelReply = "Root cause identified: Redis pool exhaustion at 14:02 UTC.";
      const { runner, calls } = createFakeRunner({
        providerIds: ["claude"],
        onOneShot: async () => modelReply,
      });
      const executor = createRunnerBotModelExecutor(runner);
      expect(executor).toBeDefined();

      const res = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Analyze the p99 latency spike",
        projectId: "proj-1",
        actorId: "local-human",
        vault: env.vault,
        broadcaster: env.broadcaster,
        modelExecutor: executor,
      });

      expect(res.ok).toBe(true);
      if (!res.ok) return;
      expect(res.run.state).toBe("DONE");
      expect(res.run.summary).toBe(modelReply);

      expect(calls).toHaveLength(1);
      expect(calls[0]).toMatchObject({
        name: "provider.oneShot",
        providerId: "claude",
        prompt: "Analyze the p99 latency spike",
        system: "ops_incident",
        model: "claude-sonnet-4-5",
        timeoutMs: 60_000,
      });

      const runtime = new BotRunRuntime(env.db, {
        vault: env.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      expect(runtime.verifyRunEventChain(res.run.runId).valid).toBe(true);

      const steps = runtime.listSteps(res.run.runId);
      expect(steps).toHaveLength(1);
      expect(steps[0]?.kind).toBe("llm_turn");
      expect(steps[0]?.actionClass).toBe("read_local");
      expect(steps[0]?.sideEffect).toBe(false);
      expect(steps[0]?.state).toBe("succeeded");

      const deliverables = runtime.listDeliverables(res.run.runId);
      expect(deliverables).toHaveLength(1);
      expect(deliverables[0]?.receiptState).toBe("SEALED");
      const blob = env.vault.get(deliverables[0]?.vaultRef ?? "");
      expect(blob).not.toBeNull();
      const parsedReport = JSON.parse(blob?.bytes.toString("utf8") ?? "{}") as {
        summary?: string;
      };
      expect(parsedReport.summary).toBe(modelReply);

      const eventTypes = runtime.listRunEvents(res.run.runId).map((e) => e.type);
      expect(eventTypes).toContain("deliverable.sealed");
      expect(eventTypes).toContain("run.outcome");

      const statusStates = env.broadcastEvents
        .filter((e) => e.type === "bot.status_changed")
        .map((e) => e.payload.state);
      expect(statusStates).toEqual(["RUNNING", "DONE"]);
      expect(env.broadcastEvents.some((e) => e.type === "bot.deliverable_sealed")).toBe(true);
    } finally {
      env.close();
    }
  });

  it("fails closed per I9 into FAILED state when provider rejects or returns empty output", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-live-fail",
        slug: "live-fail",
        displayName: "Fail Closed Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-fail"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;

      const { runner: errRunner } = createFakeRunner({
        providerIds: ["codex"],
        onOneShot: async () => {
          throw new Error("provider timed out after 60000ms");
        },
      });
      const errRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Fetch quarterly metrics",
        actorId: "local-human",
        vault: env.vault,
        broadcaster: env.broadcaster,
        modelExecutor: createRunnerBotModelExecutor(errRunner),
      });

      expect(errRes.ok).toBe(false);
      if (errRes.ok) return;
      expect(errRes.status).toBe(502);
      expect(errRes.code).toBe("bot_execution_failed");
      expect(errRes.message).toContain("timed out");

      const runRow = env.db
        .prepare("SELECT run_id, state FROM bot_runs WHERE bot_id = ? ORDER BY created_at DESC")
        .get(bot.botId) as { run_id: string; state: string };
      expect(runRow.state).toBe("FAILED");

      const runtime = new BotRunRuntime(env.db, {
        vault: env.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      expect(runtime.verifyRunEventChain(runRow.run_id).valid).toBe(true);
      expect(runtime.listSteps(runRow.run_id)[0]?.state).toBe("failed");
      expect(runtime.listDeliverables(runRow.run_id)).toHaveLength(0);
      expect(
        runtime
          .listRunEvents(runRow.run_id)
          .some((e) => e.type === "run.outcome" && e.payloadJson.includes('"FAILED"')),
      ).toBe(true);

      const statusStates = env.broadcastEvents
        .filter((e) => e.type === "bot.status_changed")
        .map((e) => e.payload.state);
      expect(statusStates).toEqual(["RUNNING", "FAILED"]);

      const { runner: emptyRunner } = createFakeRunner({
        providerIds: ["codex"],
        onOneShot: async () => "   \n  ",
      });
      const emptyRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Empty output test",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: createRunnerBotModelExecutor(emptyRunner),
      });
      expect(emptyRes.ok).toBe(false);
      if (!emptyRes.ok) {
        expect(emptyRes.status).toBe(502);
        expect(emptyRes.code).toBe("empty_model_response");
      }
    } finally {
      env.close();
    }
  });

  it("executes agy bot runs via provider.oneShot and rejects retired gemini harness with unsupported_harness", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-agy-check",
        slug: "agy-check",
        displayName: "Agy Live Bot",
        kind: "specialist",
        role: "coding",
        soulSha256: sha256Hex("soul-agy"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const { runner, calls } = createFakeRunner({
        providerIds: ["claude", "agy"],
        onOneShot: async (req) => `ok:${req.providerId}:${req.model ?? "default"}`,
      });
      const executor = createRunnerBotModelExecutor(runner);
      expect(executor).toBeDefined();

      expect(
        await executor?.execute({
          bot,
          binding: {
            harness: "agy",
            model: "gemini-4-neon-high",
            authMode: "host_cli_login",
            endpoint: null,
          },
          prompt: "Run task",
        }),
      ).toBe("ok:agy:gemini-4-neon-high");
      expect(calls).toHaveLength(1);

      let caught: unknown;
      try {
        await executor?.execute({
          bot,
          binding: {
            harness: "gemini",
            model: "gemini-2.5-pro",
            authMode: "host_cli_login",
            endpoint: null,
          },
          prompt: "Legacy retired harness",
        });
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(BotModelExecutionError);
      expect((caught as BotModelExecutionError).code).toBe("unsupported_harness");

      const { runner: agyOnlyRunner, calls: agyOnlyCalls } = createFakeRunner({
        providerIds: ["agy"],
        onOneShot: async () => "Agy deliverable summary",
      });
      const agyRun = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Run on agy",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: createRunnerBotModelExecutor(agyOnlyRunner),
      });
      expect(agyRun.ok).toBe(true);
      expect(agyOnlyCalls).toHaveLength(1);
    } finally {
      env.close();
    }
  });

  it("maps harnesses (agy, grok, cursor, acp, no-binding) and rejects unsupported local endpoints", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-harness-map",
        slug: "harness-map",
        displayName: "Harness Map Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-map"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;

      const { runner, calls } = createFakeRunner({
        providerIds: ["agy", "grok", "cursor", "opencode"],
        onOneShot: async (req) => `ok:${req.providerId}:${req.model ?? "default"}`,
      });
      const executor = createRunnerBotModelExecutor(runner);
      expect(executor).toBeDefined();

      expect(
        await executor?.execute({
          bot,
          binding: {
            harness: "agy",
            model: "gemini-4-neon-high",
            authMode: "none",
            endpoint: null,
          },
          prompt: "p1",
        }),
      ).toBe("ok:agy:gemini-4-neon-high");

      expect(
        await executor?.execute({
          bot,
          binding: { harness: "grok", model: "grok-3", authMode: "none", endpoint: null },
          prompt: "p2",
        }),
      ).toBe("ok:grok:grok-3");

      expect(
        await executor?.execute({
          bot,
          binding: { harness: "cursor", model: "cursor-fast", authMode: "none", endpoint: null },
          prompt: "p3",
        }),
      ).toBe("ok:cursor:cursor-fast");

      expect(
        await executor?.execute({
          bot,
          binding: { harness: "acp", model: "acp-1", authMode: "none", endpoint: null },
          prompt: "p4",
        }),
      ).toBe("ok:opencode:acp-1");

      expect(
        await executor?.execute({
          bot,
          binding: null,
          prompt: "p5",
        }),
      ).toBe("ok:agy:default");

      expect(calls.map((c) => c.providerId)).toEqual(["agy", "grok", "cursor", "opencode", "agy"]);

      await expect(
        executor?.execute({
          bot,
          binding: {
            harness: "ollama",
            model: "llama3.2",
            authMode: "none",
            endpoint: "http://127.0.0.1:11434",
          },
          prompt: "local",
        }),
      ).rejects.toThrow(/ollama/i);

      await expect(
        executor?.execute({
          bot,
          binding: {
            harness: "lmstudio",
            model: "qwen",
            authMode: "none",
            endpoint: "http://127.0.0.1:1234",
          },
          prompt: "local",
        }),
      ).rejects.toThrow(/lmstudio/i);

      const { runner: acpRunner } = createFakeRunner({
        providerIds: ["acp"],
        onOneShot: async (req) => `acp:${req.providerId}`,
      });
      const acpExecutor = createRunnerBotModelExecutor(acpRunner);
      expect(
        await acpExecutor?.execute({
          bot,
          binding: { harness: "acp", model: "custom-acp", authMode: "none", endpoint: null },
          prompt: "p6",
        }),
      ).toBe("acp:acp");
    } finally {
      env.close();
    }
  });

  it("DC2 paired test: L0 allows plain chat with 0 approvals/0 runs/0 side-effects, blocks side-effecting action until 1-use CAS approval, and fails closed with 503 no_provider_available when no live providers exist", async () => {
    const env = createTestEnv();
    try {
      const l0Bot = env.botStore.createBot({
        botId: "bot-l0-live",
        slug: "l0-live",
        displayName: "L0 Live Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-l0-live"),
        autonomyLevel: 0,
        execTier: 1,
      }).bot;

      const spyExecute = vi.fn(async () => "안녕하세요! 무엇을 도와드릴까요?");
      const spyExecutor: BotModelExecutor = { execute: spyExecute };

      const plainChatRes = await executeBotChatTurn({
        db: env.db,
        botId: l0Bot.botId,
        prompt: "안녕하세요",
        actorId: "local-human",
        vault: env.vault,
        broadcaster: env.broadcaster,
        modelExecutor: spyExecutor,
      });
      expect(plainChatRes.ok).toBe(true);
      if (plainChatRes.ok) {
        expect(plainChatRes.assistantMessage.content).toBe("안녕하세요! 무엇을 도와드릴까요?");
        expect(plainChatRes.statusCode).toBe("completed");
      }
      expect(spyExecute).toHaveBeenCalledTimes(1);
      const runsAfterPlainChat = env.db
        .prepare("SELECT COUNT(*) AS cnt FROM bot_runs WHERE bot_id = ?")
        .get(l0Bot.botId) as { cnt: number };
      const approvalsAfterPlainChat = env.db
        .prepare("SELECT COUNT(*) AS cnt FROM bot_approvals WHERE bot_id = ?")
        .get(l0Bot.botId) as { cnt: number };
      expect(runsAfterPlainChat.cnt).toBe(0);
      expect(approvalsAfterPlainChat.cnt).toBe(0);

      let sideEffectCount = 0;
      const gatedRes = await evaluateAndGateBotToolCall({
        db: env.db,
        bot: l0Bot,
        actorId: "local-human",
        prompt: "외부 메시지 전송",
        proposed: {
          tool: "external.post_message",
          actionClass: "write_external",
          reversible: false,
          target: { kind: "connector", value: "slack:general" },
          args: { text: "hello team" },
        },
        actionExecutor: async () => {
          sideEffectCount += 1;
          return { ok: true, summary: "sent", externalEffectRef: "ext-1" };
        },
        broadcaster: env.broadcaster,
        vault: env.vault,
      });
      expect(gatedRes.kind).toBe("awaiting_approval");
      expect(sideEffectCount).toBe(0);
      if (gatedRes.kind === "awaiting_approval") {
        const execAfterApproval = await consumeAndExecutePendingAction({
          db: env.db,
          approvalId: gatedRes.approvalId,
          actorId: "local-human",
          channel: "desktop",
          actionExecutor: async () => {
            sideEffectCount += 1;
            return { ok: true, summary: "sent", externalEffectRef: "ext-1" };
          },
          broadcaster: env.broadcaster,
          vault: env.vault,
        });
        expect(execAfterApproval.ok).toBe(true);
        expect(sideEffectCount).toBe(1);
      }

      expect(createRunnerBotModelExecutor(undefined)).toBeUndefined();
      expect(
        createRunnerBotModelExecutor(createFakeRunner({ providerIds: [] }).runner),
      ).toBeUndefined();
      expect(
        createRunnerBotModelExecutor(createFakeRunner({ providerIds: ["fake"] }).runner),
      ).toBeUndefined();

      const l2Bot = env.botStore.createBot({
        botId: "bot-offline-fail-closed",
        slug: "offline-fail-closed",
        displayName: "Offline Fail Closed Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-offline"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const liveFailRes = await executeBotRunLive({
        db: env.db,
        botId: l2Bot.botId,
        prompt: "Live run without provider",
        actorId: "local-human",
        vault: env.vault,
        broadcaster: env.broadcaster,
        modelExecutor: undefined,
      });
      expect(liveFailRes.ok).toBe(false);
      if (!liveFailRes.ok) {
        expect(liveFailRes.status).toBe(503);
        expect(liveFailRes.code).toBe("no_provider_available");
      }
      const failedRow = env.db
        .prepare(
          "SELECT run_id, state FROM bot_runs WHERE bot_id = ? ORDER BY created_at DESC LIMIT 1",
        )
        .get(l2Bot.botId) as { run_id: string; state: string };
      expect(failedRow.state).toBe("FAILED");
      const runtime = new BotRunRuntime(env.db, {
        vault: env.vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      expect(runtime.verifyRunEventChain(failedRow.run_id).valid).toBe(true);
      expect(runtime.listDeliverables(failedRow.run_id)).toHaveLength(0);

      const syncOfflineRes = executeBotRun({
        db: env.db,
        botId: l2Bot.botId,
        prompt: "Offline synchronous unit run",
        actorId: "local-human",
        vault: env.vault,
      });
      expect(syncOfflineRes.ok).toBe(true);
      if (syncOfflineRes.ok) {
        expect(syncOfflineRes.run.state).toBe("DONE");
        expect(syncOfflineRes.run.summary).toContain("Completed");
      }
    } finally {
      env.close();
    }
  });

  it("halts mid-flight live execution if E-Stop is engaged while model is running", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-estop-midflight",
        slug: "estop-midflight",
        displayName: "Estop Midflight Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-estop-mid"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const executor: BotModelExecutor = {
        execute: async () => {
          env.botStore.triggerEstop();
          return "Late model response after estop";
        },
      };

      const res = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Run during estop",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: executor,
      });
      expect(res.ok).toBe(false);
      if (!res.ok) {
        expect(res.status).toBe(409);
        expect(res.code).toBe("E_ESTOP");
      }
      const row = env.db.prepare("SELECT state FROM bot_runs WHERE bot_id = ?").get(bot.botId) as {
        state: string;
      };
      expect(row.state).toBe("ESTOPPED");
    } finally {
      env.close();
    }
  });

  it("wires live runner execution into POST /api/bots/:botId/runs and orchestrator dispatch_bot", async () => {
    const env = createTestEnv();
    const homeDir = mkdtempSync(join(tmpdir(), "codeden-bot-live-"));
    tempDirs.push(homeDir);
    try {
      const bot = env.botStore.createBot({
        botId: "bot-route-live",
        slug: "route-live-bot",
        displayName: "Route Live Bot",
        kind: "specialist",
        role: "research_watch",
        soulSha256: sha256Hex("soul-route-live"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const { runner: okRunner } = createFakeRunner({
        providerIds: ["claude"],
        onOneShot: async (req) => `Live HTTP answer for: ${req.prompt}`,
      });
      const routes = createBotsRoutes({
        db: env.db,
        broadcaster: env.broadcaster,
        runner: okRunner,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-1" }),
      });

      const okRes = await routes.request(`/${bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Summarize release notes" }),
      });
      expect(okRes.status).toBe(201);
      const okJson = (await okRes.json()) as { run: { state: string; summary: string } };
      expect(okJson.run.state).toBe("DONE");
      expect(okJson.run.summary).toBe("Live HTTP answer for: Summarize release notes");

      const { runner: failingRunner } = createFakeRunner({
        providerIds: ["claude"],
        onOneShot: async () => {
          throw new Error("upstream 503");
        },
      });
      const failingRoutes = createBotsRoutes({
        db: env.db,
        runner: failingRunner,
        resolveActor: () => ({ kind: "desktop_owner", id: "owner-1" }),
      });
      const failRes = await failingRoutes.request(`/${bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Trigger provider error" }),
      });
      expect(failRes.status).toBe(502);
      const failJson = (await failRes.json()) as { error: { code: string; message: string } };
      expect(failJson.error.code).toBe("bot_execution_failed");
      expect(failJson.error.message).toContain("upstream 503");

      const mcpServices = {
        botDb: env.db,
        botBroadcaster: env.broadcaster,
        runner: okRunner,
        paths: { home: homeDir },
      } as unknown as AppServices;

      const dispatched = (await dispatchBot.handler(
        { bot: "route-live-bot", prompt: "MCP live dispatch test" },
        {
          services: mcpServices,
          role: "orchestrator",
          sessionId: "sess-orch-1",
          projectId: null,
          caller: "mcp",
          signal: new AbortController().signal,
        },
      )) as { dispatched: boolean; run: { state: string; summary: string } };
      expect(dispatched.dispatched).toBe(true);
      expect(dispatched.run.state).toBe("DONE");
      expect(dispatched.run.summary).toBe("Live HTTP answer for: MCP live dispatch test");
    } finally {
      env.close();
    }
  });

  it("prefers active bot over paused bot on fuzzy explicit lookup in resolveTargetBot", () => {
    const env = createTestEnv();
    try {
      const pausedBot = env.botStore.createBot({
        botId: "bot-res-paused",
        slug: "research-paused",
        displayName: "Research Paused",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-p"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;
      env.db.prepare("UPDATE bots SET state = 'paused' WHERE bot_id = ?").run(pausedBot.botId);

      const activeBot = env.botStore.createBot({
        botId: "bot-res-active",
        slug: "research-active",
        displayName: "Research Active",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-a"),
        autonomyLevel: 1,
        execTier: 1,
      }).bot;

      const fuzzy = resolveTargetBot(env.db, { bot: "research", prompt: "hello" });
      expect(fuzzy.ok).toBe(true);
      if (fuzzy.ok) {
        expect(fuzzy.bot.botId).toBe(activeBot.botId);
      }

      const exactPaused = resolveTargetBot(env.db, { bot: "research-paused", prompt: "hello" });
      expect(exactPaused.ok).toBe(true);
      if (exactPaused.ok) {
        expect(exactPaused.bot.botId).toBe(pausedBot.botId);
      }
    } finally {
      env.close();
    }
  });

  it("handles real engageBotPlatformEstop mid-flight (both resolve and throw) with 409 E_ESTOP instead of 500", async () => {
    const env = createTestEnv();
    const homeDir = mkdtempSync(join(tmpdir(), "codeden-bot-estop-"));
    tempDirs.push(homeDir);
    try {
      const botPlatform = createBotPlatformWiring({
        db: env.db,
        homeDir,
        afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
        resolveRepoPath: () => homeDir,
        runners: singleRunner(runnerPort(() => undefined)),
      });
      const bot = env.botStore.createBot({
        botId: "bot-real-estop",
        slug: "real-estop",
        displayName: "Real Estop Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-real-estop"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const resolveExecutor: BotModelExecutor = {
        execute: async () => {
          engageBotPlatformEstop({ db: env.db, botPlatform });
          return "Late reply after real estop";
        },
      };
      const resResolve = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Run then real estop resolve",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: resolveExecutor,
      });
      expect(resResolve.ok).toBe(false);
      if (!resResolve.ok) {
        expect(resResolve.status).toBe(409);
        expect(resResolve.code).toBe("E_ESTOP");
      }

      env.botStore.clearEstop({ clearedBy: "owner", channel: "desktop" });

      const throwExecutor: BotModelExecutor = {
        execute: async () => {
          engageBotPlatformEstop({ db: env.db, botPlatform });
          throw new Error("downstream cancelled");
        },
      };
      const resThrow = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Run then real estop throw",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: throwExecutor,
      });
      expect(resThrow.ok).toBe(false);
      if (!resThrow.ok) {
        expect(resThrow.status).toBe(409);
        expect(resThrow.code).toBe("E_ESTOP");
      }

      const rows = env.db
        .prepare("SELECT state FROM bot_runs WHERE bot_id = ?")
        .all(bot.botId) as Array<{ state: string }>;
      expect(rows.map((r) => r.state)).toEqual(["ESTOPPED", "ESTOPPED"]);
    } finally {
      env.close();
    }
  });

  it("rejects deleted explicit bindingId with binding_not_found without falling back to another provider", async () => {
    const env = createTestEnv();
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-ephemeral",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-deleted-binding",
        slug: "deleted-binding",
        displayName: "Deleted Binding Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-del-bind"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: "bind-ephemeral",
      }).bot;
      env.db.exec("PRAGMA foreign_keys = OFF;");
      env.db.prepare("DELETE FROM provider_bindings WHERE binding_id = ?").run("bind-ephemeral");
      env.db.exec("PRAGMA foreign_keys = ON;");

      const { runner, calls } = createFakeRunner({ providerIds: ["codex"] });
      const res = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Must not fall back to codex",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: createRunnerBotModelExecutor(runner),
      });
      expect(res.ok).toBe(false);
      if (!res.ok) {
        expect(res.status).toBe(404);
        expect(res.code).toBe("binding_not_found");
      }
      expect(calls).toHaveLength(0);
    } finally {
      env.close();
    }
  });

  it("respects providers.disabled and utilityModel preferences in createRunnerBotModelExecutor", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-prefs",
        slug: "prefs-bot",
        displayName: "Prefs Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-prefs"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const { runner: allDisabledRunner } = createFakeRunner({ providerIds: ["claude", "codex"] });
      expect(
        createRunnerBotModelExecutor(allDisabledRunner, {
          disabledProviders: ["claude", "codex"],
        }),
      ).toBeUndefined();

      const { runner, calls } = createFakeRunner({
        providerIds: ["claude", "codex", "opencode"],
        onOneShot: async (req) => `used:${req.providerId}:${req.model ?? "default"}`,
      });
      const executor = createRunnerBotModelExecutor(runner, {
        disabledProviders: ["claude"],
        utilityModel: { provider: "opencode", model: "opencode-fast" },
      });
      expect(executor).toBeDefined();

      const output = await executor?.execute({
        bot,
        binding: null,
        prompt: "Pick utility provider",
      });
      expect(output).toBe("used:opencode:opencode-fast");
      expect(calls[0]).toMatchObject({ providerId: "opencode", model: "opencode-fast" });

      await expect(
        executor?.execute({
          bot,
          binding: {
            harness: "claude-code",
            model: "claude-sonnet-4-5",
            authMode: "host_cli_login",
            endpoint: null,
          },
          prompt: "Disabled binding",
        }),
      ).rejects.toMatchObject({ code: "provider_disabled" });
    } finally {
      env.close();
    }
  });

  it("enforces per-bot lock (409 bot_busy), concurrency cap (429), and aborts hanging one-shot via AbortController on E-Stop", async () => {
    const env = createTestEnv();
    try {
      const bot1 = env.botStore.createBot({
        botId: "bot-lock-1",
        slug: "lock-1",
        displayName: "Lock 1",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-lock-1"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      const bot2 = env.botStore.createBot({
        botId: "bot-lock-2",
        slug: "lock-2",
        displayName: "Lock 2",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-lock-2"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const gate = Promise.withResolvers<string>();
      const inFlight = Promise.withResolvers<void>();
      let observedAborted = false;
      const blockingExecutor: BotModelExecutor = {
        execute: ({ signal }) => {
          inFlight.resolve();
          return new Promise<string>((resolve, reject) => {
            signal?.addEventListener(
              "abort",
              () => {
                observedAborted = true;
                reject(new BotModelExecutionError("E_ESTOP", "aborted"));
              },
              { once: true },
            );
            void gate.promise.then(resolve, reject);
          });
        },
      };

      const firstRun = executeBotRunLive({
        db: env.db,
        botId: bot1.botId,
        prompt: "Long running task",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: blockingExecutor,
        maxConcurrentRuns: 1,
      });
      await inFlight.promise;

      const busyRes = await executeBotRunLive({
        db: env.db,
        botId: bot1.botId,
        prompt: "Concurrent same bot",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: blockingExecutor,
      });
      expect(busyRes).toMatchObject({ ok: false, status: 409, code: "bot_busy" });

      const capRes = await executeBotRunLive({
        db: env.db,
        botId: bot2.botId,
        prompt: "Exceeds concurrency cap",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: blockingExecutor,
        maxConcurrentRuns: 1,
      });
      expect(capRes).toMatchObject({ ok: false, status: 429, code: "bot_concurrency_limit" });

      env.botStore.triggerEstop();
      expect(abortActiveBotRuns(env.db)).toBe(1);
      const abortedRes = await firstRun;
      expect(observedAborted).toBe(true);
      expect(abortedRes).toMatchObject({ ok: false, status: 409, code: "E_ESTOP" });
    } finally {
      env.close();
    }
  });

  it("refuses sealing DONE if bot is paused or policyEpoch changed mid-run", async () => {
    const env = createTestEnv();
    try {
      const botPaused = env.botStore.createBot({
        botId: "bot-mid-pause",
        slug: "mid-pause",
        displayName: "Mid Pause Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-mid-pause"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const pauseRes = await executeBotRunLive({
        db: env.db,
        botId: botPaused.botId,
        prompt: "Pause mid-run",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: {
          execute: async () => {
            env.db
              .prepare("UPDATE bots SET state = 'paused' WHERE bot_id = ?")
              .run(botPaused.botId);
            return "Should not seal when paused";
          },
        },
      });
      expect(pauseRes).toMatchObject({ ok: false, status: 409, code: "bot_paused" });
      const pausedRunRow = env.db
        .prepare("SELECT state FROM bot_runs WHERE bot_id = ?")
        .get(botPaused.botId) as { state: string };
      expect(pausedRunRow.state).toBe("FAILED");

      const botEpoch = env.botStore.createBot({
        botId: "bot-mid-epoch",
        slug: "mid-epoch",
        displayName: "Mid Epoch Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-mid-epoch"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const epochRes = await executeBotRunLive({
        db: env.db,
        botId: botEpoch.botId,
        prompt: "Epoch bump mid-run",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: {
          execute: async () => {
            env.db
              .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1 WHERE bot_id = ?")
              .run(botEpoch.botId);
            return "Should not seal after epoch bump";
          },
        },
      });
      expect(epochRes).toMatchObject({ ok: false, status: 409, code: "policy_epoch_changed" });
    } finally {
      env.close();
    }
  });

  it("blocks secret leaks in deliverable output, bounds huge output/stderr, and preserves runner error codes", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-verify-bounds",
        slug: "verify-bounds",
        displayName: "Verify Bounds Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-vb"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const leakToken = "ghp_1234567890abcdef1234567890abcdef1234";
      const leakRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Check token safety",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: { execute: async () => `Here is the key: ${leakToken}` },
      });
      expect(leakRes).toMatchObject({
        ok: false,
        status: 502,
        code: "deliverable_validation_failed",
      });
      const leakEvents = env.db.prepare("SELECT payload_json FROM bot_run_events").all() as Array<{
        payload_json: string;
      }>;
      expect(leakEvents.some((e) => e.payload_json.includes(leakToken))).toBe(false);

      const hugeOutput = "x".repeat(10_000);
      const boundedOk = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Produce large output",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: { execute: async () => hugeOutput },
      });
      expect(boundedOk.ok).toBe(true);
      if (boundedOk.ok) {
        expect(boundedOk.run.summary?.length).toBeLessThanOrEqual(4_000);
        expect(boundedOk.run.summary).toContain("...[truncated]");
      }

      const hugeStderr = "stderr-boom-".repeat(1_000);
      const runnerErrRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Trigger runner code",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: {
          execute: async () => {
            throw new RunnerCommandError("provider_timeout", hugeStderr);
          },
        },
      });
      expect(runnerErrRes).toMatchObject({ ok: false, status: 502, code: "provider_timeout" });
      if (!runnerErrRes.ok) {
        expect(runnerErrRes.message.length).toBeLessThanOrEqual(512);
      }
    } finally {
      env.close();
    }
  });

  it("filters oneShot:false providers in runnerOneShot and propagates provider.oneShot.abort on E-Stop", async () => {
    const env = createTestEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-abort-prop",
        slug: "abort-prop",
        displayName: "Abort Propagation Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-abort-prop"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const abortedIds: string[] = [];
      let startedRequestId: string | undefined;
      let releaseOneShot: ((value: string) => void) | undefined;

      const runner: RunnerPort = {
        isConnected: () => true,
        runnerId: () => "runner-abort-test",
        providers: () => [
          {
            id: "agy",
            displayName: "Antigravity (agy)",
            capabilities: { ...makeCapabilities(), oneShot: false },
            models: [{ id: "default", label: "Default", efforts: [], isDefault: true }],
          },
          {
            id: "grok",
            displayName: "Grok",
            capabilities: { ...makeCapabilities(), oneShot: true },
            models: [{ id: "grok-3", label: "Grok 3", efforts: [], isDefault: true }],
          },
        ],
        mcpProxyUrl: () => null,
        waitForConnection: async () => true,
        request: async <N extends RunnerCommandName>(
          command: RunnerCommandOf<N>,
        ): Promise<RunnerCommandResult<N>> => {
          if (command.name === "provider.oneShot") {
            const cmd = command as RunnerCommandOf<"provider.oneShot">;
            expect(cmd.providerId).toBe("grok");
            startedRequestId = cmd.oneShotRequestId;
            const text = await new Promise<string>((resolve) => {
              releaseOneShot = resolve;
            });
            return { text, model: cmd.model ?? "grok-3" } as RunnerCommandResult<N>;
          }
          if (command.name === "provider.oneShot.abort") {
            const cmd = command as RunnerCommandOf<"provider.oneShot.abort">;
            abortedIds.push(cmd.oneShotRequestId);
            releaseOneShot?.("");
            return { aborted: true } as RunnerCommandResult<N>;
          }
          throw new Error(`Unexpected command: ${command.name}`);
        },
      };

      const executor = createRunnerBotModelExecutor(runner);
      expect(executor).toBeDefined();

      const runPromise = executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Watch cluster health",
        actorId: "local-human",
        vault: env.vault,
        broadcaster: env.broadcaster,
        modelExecutor: executor,
      });

      await vi.waitFor(() => expect(startedRequestId).toBeDefined());
      env.botStore.triggerEstop();
      expect(abortActiveBotRuns(env.db, "estop")).toBe(1);

      const res = await runPromise;
      expect(res).toMatchObject({ ok: false, status: 409, code: "E_ESTOP" });
      await vi.waitFor(() => expect(abortedIds).toEqual([startedRequestId]));
    } finally {
      env.close();
    }
  });
});
