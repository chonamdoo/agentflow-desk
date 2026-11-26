import { createHash } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type {
  ProviderCapabilities,
  ProviderInfo,
  RunnerCommandName,
  RunnerCommandOf,
  RunnerCommandResult,
} from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import { FakeHarness } from "../src/bots/harness/fake-harness";
import { MemoryArtifactVault } from "../src/bots/receipts/receipt-validators";
import {
  abortActiveBotRuns,
  type BotModelExecutionRequest,
  createFakeHarnessModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRunLive,
} from "../src/bots/runtime/bot-live-run";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { openDatabase } from "../src/db/client";
import { dispatchBot } from "../src/mcp/tools/orchestrator/bots";
import { createBotsRoutes } from "../src/routes/bots";
import type { AppServices } from "../src/services/container";
import type { RunnerPort } from "../src/services/runner-port";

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
    oneShot: true,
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
    runnerId: () => "runner-test-routing",
    providers: () =>
      opts.providerIds.map(
        (id): ProviderInfo => ({
          id,
          displayName: id,
          capabilities: makeCapabilities(),
          models: [{ id: `${id}-default`, label: `${id}-default`, efforts: [], isDefault: true }],
        }),
      ),
    mcpProxyUrl: () => null,
    waitForConnection: async () => true,
    request: async <N extends RunnerCommandName>(
      command: RunnerCommandOf<N>,
    ): Promise<RunnerCommandResult<N>> => {
      if (command.name === "provider.oneShot") {
        const cmd = command as RunnerCommandOf<"provider.oneShot">;
        calls.push(cmd);
        const text = opts.onOneShot
          ? await opts.onOneShot(cmd)
          : `reply:${cmd.providerId}:${cmd.model ?? "default"}`;
        return {
          text,
          model: cmd.model ?? `${cmd.providerId}-default`,
        } as RunnerCommandResult<N>;
      }
      throw new Error(`Unexpected runner command: ${command.name}`);
    },
  };
  return { runner, calls };
}

function createEnv() {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db, { skipSchemaInit: true });
  const vault = new MemoryArtifactVault();
  const runtime = new BotRunRuntime(db, {
    vault,
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  return { db, botStore, vault, runtime, close: () => opened.close() };
}

describe("bot_route_steps, multi-step FakeHarness execution, E-Stop, timeoutMs, and dispatch_bot", () => {
  it("bumps policy_epoch when bot_route_steps or a referenced provider_binding changes", () => {
    const env = createEnv();
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-draft",
        harness: "agy",
        model: "gemini-4-flash",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      env.botStore.upsertProviderBinding({
        bindingId: "bind-polish",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-epoch-steps",
        slug: "epoch-steps",
        displayName: "Epoch Steps Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-epoch-steps"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      expect(bot.policyEpoch).toBe(1);

      env.botStore.setBotRouteSteps(bot.botId, [
        { seq: 1, stepKey: "draft", slot: "bot_draft", bindingId: "bind-draft" },
        { seq: 2, stepKey: "polish", slot: "bot_polish", bindingId: "bind-polish" },
      ]);
      expect(env.botStore.getBot(bot.botId)?.policyEpoch).toBe(2);

      env.botStore.upsertProviderBinding({
        bindingId: "bind-polish",
        harness: "claude-code",
        model: "claude-opus-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      expect(env.botStore.getBot(bot.botId)?.policyEpoch).toBe(3);

      const deleted = env.botStore.deleteBotRouteSteps(bot.botId);
      expect(deleted).toBe(2);
      expect(env.botStore.getBot(bot.botId)?.policyEpoch).toBe(4);
    } finally {
      env.close();
    }
  });

  it("runs a 2-step FakeHarness bot with distinct expectedBinding per step, emits bot.route_resolved, seals once, and catches binding mismatch", async () => {
    const env = createEnv();
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-step-1",
        harness: "agy",
        model: "gemini-4-draft",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      env.botStore.upsertProviderBinding({
        bindingId: "bind-step-2",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-two-step",
        slug: "two-step-bot",
        displayName: "Two Step Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-two-step"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      env.botStore.setBotRouteSteps(bot.botId, [
        { seq: 1, stepKey: "draft", slot: "bot_draft", bindingId: "bind-step-1" },
        { seq: 2, stepKey: "polish", slot: "bot_polish", bindingId: "bind-step-2" },
      ]);

      const harness = new FakeHarness();
      const observedRequests: BotModelExecutionRequest[] = [];
      let callCount = 0;
      const step1Executor = createFakeHarnessModelExecutor({
        harness,
        scriptEvents: [{ type: "assistant_text", text: "Draft outline: A, B, C.", tokens: 10 }],
        onSessionStarted: ({ request }) => observedRequests.push(request),
      });
      const step2Executor = createFakeHarnessModelExecutor({
        harness,
        scriptEvents: [
          {
            type: "assistant_text",
            text: "Polished report based on Draft outline: A, B, C.",
            tokens: 10,
          },
        ],
        onSessionStarted: ({ request }) => observedRequests.push(request),
      });
      const routingExecutor = {
        execute: async (req: BotModelExecutionRequest) => {
          callCount += 1;
          return callCount === 1 ? step1Executor.execute(req) : step2Executor.execute(req);
        },
      };

      const res = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Summarize Q4 latency trends",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: routingExecutor,
      });

      expect(res.ok).toBe(true);
      if (!res.ok) return;
      expect(res.run.state).toBe("DONE");
      expect(res.run.summary).toBe("Polished report based on Draft outline: A, B, C.");

      expect(observedRequests).toHaveLength(2);
      expect(observedRequests[0]?.expectedBinding).toEqual({
        harness: "agy",
        model: "gemini-4-draft",
        providerId: "agy",
      });
      expect(observedRequests[1]?.expectedBinding).toEqual({
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        providerId: "claude",
      });
      expect(observedRequests[1]?.prompt).toContain("Draft outline: A, B, C.");

      const steps = env.runtime.listSteps(res.run.runId);
      expect(steps).toHaveLength(2);
      expect(steps.map((s) => [s.kind, s.state])).toEqual([
        ["llm_turn", "succeeded"],
        ["llm_turn", "succeeded"],
      ]);

      const deliverables = env.runtime.listDeliverables(res.run.runId);
      expect(deliverables).toHaveLength(1);
      expect(deliverables[0]?.stepId).toBe(steps[1]?.stepId);
      expect(deliverables[0]?.receiptState).toBe("SEALED");

      const events = env.runtime.listRunEvents(res.run.runId);
      expect(events.filter((e) => e.type === "deliverable.sealed")).toHaveLength(1);
      const routeEvents = events.filter((e) => e.type === "bot.route_resolved");
      expect(routeEvents).toHaveLength(2);
      expect(JSON.parse(routeEvents[0]?.payloadJson ?? "{}")).toMatchObject({
        seq: 1,
        stepKey: "draft",
        slot: "bot_draft",
        lane: "bot_oneshot",
        bindingId: "bind-step-1",
        provider: "agy",
        model: "gemini-4-draft",
      });
      expect(JSON.parse(routeEvents[1]?.payloadJson ?? "{}")).toMatchObject({
        seq: 2,
        stepKey: "polish",
        slot: "bot_polish",
        lane: "bot_oneshot",
        bindingId: "bind-step-2",
        provider: "claude",
        model: "claude-sonnet-4-5",
      });
      expect(env.runtime.verifyRunEventChain(res.run.runId).valid).toBe(true);

      const mismatchRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Trigger mismatch guard",
        actorId: "local-human",
        vault: env.vault,
        expectedBinding: { harness: "codex", model: "wrong-model" },
        modelExecutor: createFakeHarnessModelExecutor({
          harness: new FakeHarness(),
          scriptEvents: [{ type: "assistant_text", text: "should not run", tokens: 10 }],
        }),
      });
      expect(mismatchRes.ok).toBe(false);
      if (!mismatchRes.ok) {
        expect(mismatchRes.code).toBe("provider_binding_mismatch");
      }
      const latestRun = env.db
        .prepare(
          "SELECT run_id, state FROM bot_runs WHERE bot_id = ? ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )
        .get(bot.botId) as { run_id: string; state: string };
      expect(latestRun.state).toBe("FAILED");
      expect(env.runtime.listDeliverables(latestRun.run_id)).toHaveLength(0);
    } finally {
      env.close();
    }
  });

  it("stops cleanly on E-Stop mid-step-2 with ESTOPPED state, 0 seals, and 0 af calls", async () => {
    const env = createEnv();
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-e1",
        harness: "agy",
        model: "gemini-4-draft",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      env.botStore.upsertProviderBinding({
        bindingId: "bind-e2",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-estop-step2",
        slug: "estop-step2",
        displayName: "Estop Step2 Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-estop-step2"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      env.botStore.setBotRouteSteps(bot.botId, [
        { seq: 1, stepKey: "draft", slot: "bot_draft", bindingId: "bind-e1" },
        { seq: 2, stepKey: "polish", slot: "bot_polish", bindingId: "bind-e2" },
      ]);

      let stepCall = 0;
      const runId = "run_estop_mid_step2";
      const res = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        runId,
        prompt: "Draft and polish report",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: {
          async execute(req) {
            stepCall += 1;
            if (stepCall === 1) {
              return "Step 1 draft complete.";
            }
            env.botStore.triggerEstop();
            abortActiveBotRuns(env.db, "owner_estop_mid_step2");
            return new Promise<string>((_resolve, reject) => {
              if (req.signal?.aborted) {
                reject(req.signal.reason);
                return;
              }
              req.signal?.addEventListener("abort", () => reject(req.signal?.reason), {
                once: true,
              });
            });
          },
        },
      });

      expect(res.ok).toBe(false);
      if (!res.ok) {
        expect(res.status).toBe(409);
        expect(res.code).toBe("E_ESTOP");
      }
      expect(stepCall).toBe(2);
      expect(env.runtime.listSteps(runId).filter((s) => s.kind === "af_delegate")).toHaveLength(0);
      const afDelegationCount = (
        env.db.prepare("SELECT COUNT(*) AS c FROM af_delegations WHERE run_id = ?").get(runId) as {
          c: number;
        }
      ).c;
      expect(afDelegationCount).toBe(0);

      const persistedRun = env.runtime.getRun(runId);
      expect(persistedRun?.state).toBe("ESTOPPED");
      expect(env.runtime.listDeliverables(runId)).toHaveLength(0);
      expect(
        env.runtime.listRunEvents(runId).filter((e) => e.type === "deliverable.sealed"),
      ).toHaveLength(0);
      expect(env.runtime.verifyRunEventChain(runId).valid).toBe(true);
    } finally {
      env.close();
    }
  });

  it("parameterizes one-shot timeoutMs up to 300_000 and rejects values > 300_000 or <= 0", async () => {
    const env = createEnv();
    try {
      const bot = env.botStore.createBot({
        botId: "bot-timeout",
        slug: "timeout-bot",
        displayName: "Timeout Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-timeout"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const { runner, calls } = createFakeRunner({ providerIds: ["claude"] });
      const executor = createRunnerBotModelExecutor(runner);

      const defaultRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Default timeout run",
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: executor,
      });
      expect(defaultRes.ok).toBe(true);
      expect(calls[0]?.timeoutMs).toBe(60_000);

      const customRes = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Long timeout run",
        timeoutMs: 300_000,
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: executor,
      });
      expect(customRes.ok).toBe(true);
      expect(calls[1]?.timeoutMs).toBe(300_000);

      const overMax = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Invalid timeout run",
        timeoutMs: 300_001,
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: executor,
      });
      expect(overMax).toMatchObject({ ok: false, status: 400, code: "invalid_timeout" });

      const nonPositive = await executeBotRunLive({
        db: env.db,
        botId: bot.botId,
        prompt: "Zero timeout run",
        timeoutMs: 0,
        actorId: "local-human",
        vault: env.vault,
        modelExecutor: executor,
      });
      expect(nonPositive).toMatchObject({ ok: false, status: 400, code: "invalid_timeout" });
      expect(calls).toHaveLength(2);

      const app = createBotsRoutes({
        db: env.db,
        runner,
        resolveActor: () => ({ kind: "desktop_owner", id: "local-human" }),
      });
      const httpBad = await app.request(`/${bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Too long", timeoutMs: 300_001 }),
      });
      expect(httpBad.status).toBe(400);

      const httpOk = await app.request(`/${bot.botId}/runs`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ prompt: "Custom HTTP timeout", timeoutMs: 180_000 }),
      });
      expect(httpOk.status).toBe(201);
      expect(calls[2]?.timeoutMs).toBe(180_000);
    } finally {
      env.close();
    }
  });

  it("supports dispatch_bot bindingId override and max-2 variants under a shared chainId, rejecting unregistered or raw model args", async () => {
    const env = createEnv();
    const homeDir = mkdtempSync(join(tmpdir(), "af-dispatch-variants-"));
    tempDirs.push(homeDir);
    try {
      env.botStore.upsertProviderBinding({
        bindingId: "bind-v1",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      env.botStore.upsertProviderBinding({
        bindingId: "bind-v2",
        harness: "codex",
        model: "gpt-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = env.botStore.createBot({
        botId: "bot-dispatch-var",
        slug: "dispatch-var",
        displayName: "Dispatch Variant Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-dispatch-var"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const { runner, calls } = createFakeRunner({ providerIds: ["claude", "codex"] });
      const services = {
        botDb: env.db,
        runner,
        paths: { home: homeDir },
      } as unknown as AppServices;
      const ctx = {
        role: "orchestrator" as const,
        caller: "mcp" as const,
        signal: new AbortController().signal,
        sessionId: "orch-1",
        projectId: null,
        services,
      };

      expect(
        dispatchBot.input.safeParse({
          bot: bot.slug,
          prompt: "Compare",
          model: "gpt-5",
        }).success,
      ).toBe(false);

      expect(
        dispatchBot.input.safeParse({
          bot: bot.slug,
          prompt: "Too many",
          variants: ["bind-v1", "bind-v2", "bind-v3"],
        }).success,
      ).toBe(false);

      await expect(
        dispatchBot.handler(
          { bot: bot.slug, prompt: "Unknown binding", bindingId: "bind-missing" },
          ctx,
        ),
      ).rejects.toThrow(/binding_not_found/);

      await expect(
        dispatchBot.handler(
          {
            bot: bot.slug,
            prompt: "Both specified",
            bindingId: "bind-v1",
            variants: ["bind-v2"],
          },
          ctx,
        ),
      ).rejects.toThrow(/invalid_dispatch_override/);

      const singleOverride = (await dispatchBot.handler(
        { bot: bot.slug, prompt: "Use v2", bindingId: "bind-v2", timeoutMs: 120_000 },
        ctx,
      )) as {
        dispatched: boolean;
        bindingId: string;
        run: { runId: string; state: string };
      };
      expect(singleOverride.dispatched).toBe(true);
      expect(singleOverride.bindingId).toBe("bind-v2");
      expect(singleOverride.run.state).toBe("DONE");
      expect(calls[0]).toMatchObject({
        providerId: "codex",
        model: "gpt-5",
        timeoutMs: 120_000,
      });

      const variantOut = (await dispatchBot.handler(
        {
          bot: bot.slug,
          prompt: "Compare approaches",
          variants: ["bind-v1", "bind-v2"],
        },
        ctx,
      )) as {
        dispatched: boolean;
        chainId: string;
        runs: Array<{ bindingId: string; run: { runId: string; state: string } }>;
      };
      expect(variantOut.dispatched).toBe(true);
      expect(variantOut.chainId).toMatch(/^chain_/);
      expect(variantOut.runs).toHaveLength(2);
      const run1Id = variantOut.runs[0]?.run.runId ?? "";
      const run2Id = variantOut.runs[1]?.run.runId ?? "";
      expect(run1Id).not.toBe(run2Id);

      const persisted1 = env.runtime.getRun(run1Id);
      const persisted2 = env.runtime.getRun(run2Id);
      expect(persisted1?.chainId).toBe(variantOut.chainId);
      expect(persisted2?.chainId).toBe(variantOut.chainId);
      expect(calls[1]).toMatchObject({ providerId: "claude", model: "claude-sonnet-4-5" });
      expect(calls[2]).toMatchObject({ providerId: "codex", model: "gpt-5" });
    } finally {
      env.close();
    }
  });
});
