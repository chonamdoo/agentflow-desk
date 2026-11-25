import { createHash } from "node:crypto";
import type {
  ProviderCapabilities,
  ProviderInfo,
  RunnerCommandName,
  RunnerCommandOf,
  RunnerCommandResult,
} from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { getBuiltinScenarioPack } from "../src/bots/scenarios/builtin-packs";
import { type Harness, startHarness, waitUntil } from "./support/harness";

const harnesses: Harness[] = [];

afterEach(async () => {
  vi.restoreAllMocks();
  while (harnesses.length > 0) {
    await harnesses.pop()?.close();
  }
});

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function stubLiveProviderOnHarness(h: Harness): void {
  const runner = h.server.services.runner;
  const origProviders = runner.providers.bind(runner);
  const origRequest = runner.request.bind(runner);
  const liveCaps: ProviderCapabilities = {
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
  const liveClaude: ProviderInfo = {
    id: "claude",
    displayName: "Claude",
    capabilities: liveCaps,
    models: [{ id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5", efforts: [], isDefault: true }],
  };
  vi.spyOn(runner, "providers").mockImplementation(() => [...origProviders(), liveClaude]);
  vi.spyOn(runner, "request").mockImplementation((async <N extends RunnerCommandName>(
    command: RunnerCommandOf<N>,
    timeoutMs?: number,
  ): Promise<RunnerCommandResult<N>> => {
    if (command.name === "provider.oneShot") {
      const cmd = command as RunnerCommandOf<"provider.oneShot">;
      return {
        text: `Completed live (${cmd.providerId}): ${cmd.prompt}`,
        model: cmd.model ?? "claude-sonnet-4-5",
      } as RunnerCommandResult<N>;
    }
    return origRequest(command, timeoutMs);
  }) as typeof runner.request);
}

describe("Bot direct execution, routine toggle, and orchestrator auto-awareness/routing", () => {
  it("supports POST/GET /api/bots/:botId/runs, PATCH /api/bots/:botId/routines/:routineId, and E-Stop enforcement", async () => {
    const h = await startHarness();
    harnesses.push(h);

    const db = h.server.database.client;
    const botStore = new BotStore(db, { skipSchemaInit: true });

    const botL0 = botStore.createBot({
      botId: "bot-l0-exec",
      slug: "research-l0",
      displayName: "Research L0 Bot",
      kind: "specialist",
      role: "research_watch",
      soulSha256: sha256Hex("soul-l0"),
      autonomyLevel: 0,
      execTier: 1,
    }).bot;

    const botL2 = botStore.createBot({
      botId: "bot-l2-exec",
      slug: "ops-l2",
      displayName: "Ops L2 Bot",
      kind: "specialist",
      role: "ops_incident",
      soulSha256: sha256Hex("soul-l2"),
      autonomyLevel: 2,
      execTier: 1,
    }).bot;

    const l0Res = await h.api("POST", `/bots/${botL0.botId}/runs`, {
      prompt: "Check public release feeds for updates",
    });
    expect(l0Res.status).toBe(201);
    const l0Body = l0Res.body as {
      run: {
        runId: string;
        botId: string;
        state: string;
        prompt: string;
        summary: string | null;
        createdAt: number;
        updatedAt: number;
      };
    };
    expect(l0Body.run.botId).toBe(botL0.botId);
    expect(l0Body.run.state).toBe("NEEDS_YOU");
    expect(l0Body.run.prompt).toBe("Check public release feeds for updates");
    expect(l0Body.run.summary).toContain("L0");

    const noProviderRes = await h.api("POST", `/bots/${botL2.botId}/runs`, {
      prompt: "Fail closed before live provider exists",
      projectId: h.projectId,
    });
    expect(noProviderRes.status).toBe(503);
    expect((noProviderRes.body as { error: { code: string } }).error.code).toBe(
      "no_provider_available",
    );

    stubLiveProviderOnHarness(h);

    const l2Res = await h.api("POST", `/bots/${botL2.botId}/runs`, {
      prompt: "Correlate latency spike alert logs",
      projectId: h.projectId,
    });
    expect(l2Res.status).toBe(201);
    const l2Body = l2Res.body as {
      run: {
        runId: string;
        botId: string;
        state: string;
        prompt: string;
        summary: string | null;
      };
    };
    expect(l2Body.run.botId).toBe(botL2.botId);
    expect(l2Body.run.state).toBe("DONE");
    expect(l2Body.run.prompt).toBe("Correlate latency spike alert logs");
    expect(l2Body.run.summary).toContain("Completed live");

    const runtime = new BotRunRuntime(db, {
      vault: h.server.botPlatform?.ports.vault ?? { get: () => null },
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    });
    expect(runtime.verifyRunEventChain(l0Body.run.runId).valid).toBe(true);
    expect(runtime.verifyRunEventChain(l2Body.run.runId).valid).toBe(true);

    const listRunsRes = await h.api("GET", `/bots/${botL2.botId}/runs`);
    expect(listRunsRes.status).toBe(200);
    const listedRuns = (
      listRunsRes.body as { runs: Array<{ runId: string; state: string; prompt: string }> }
    ).runs;
    expect(listedRuns[0]?.runId).toBe(l2Body.run.runId);
    expect(listedRuns[0]?.state).toBe("DONE");
    expect(listedRuns[0]?.prompt).toBe("Correlate latency spike alert logs");
    expect(listedRuns[1]?.state).toBe("FAILED");

    const missingBotRunRes = await h.api("POST", "/bots/nonexistent-bot/runs", { prompt: "hello" });
    expect(missingBotRunRes.status).toBe(404);

    await h.api("PATCH", `/bots/${botL2.botId}`, { state: "paused" });
    const pausedRunRes = await h.api("POST", `/bots/${botL2.botId}/runs`, {
      prompt: "while paused",
    });
    expect(pausedRunRes.status).toBe(409);
    expect((pausedRunRes.body as { error: { code: string } }).error.code).toBe("bot_paused");
    await h.api("PATCH", `/bots/${botL2.botId}`, { state: "active" });

    const pack = getBuiltinScenarioPack("research_watch");
    const recipeFiles = [
      {
        relPath: "research_watch.recipe.json",
        contentUtf8: JSON.stringify({
          schema: "agentflow.bot-recipe/2",
          name: pack.title,
          role: pack.summary,
          category: pack.category,
          soulTemplate: pack.instructionsMd,
          routines: pack.routines.map((r) => ({
            routineId: r.routineId,
            name: r.routineId,
            triggerKind: r.triggerKind,
            instruction: r.promptMd,
            paused: true,
          })),
        }),
      },
    ];
    const previewRes = await h.api("POST", "/bots/packs/preview", {
      format: "native_recipe_v2",
      files: recipeFiles,
    });
    expect(previewRes.status).toBe(200);
    const preview = previewRes.body as { intentId: string; previewSha256: string };
    const aprCreate = await h.api("POST", "/bots/packs/install-approvals", {
      intentId: preview.intentId,
      payloadSha256: preview.previewSha256,
      policyEpoch: 1,
    });
    expect(aprCreate.status).toBe(201);
    const approvalId = (aprCreate.body as { approval: { approvalId: string } }).approval.approvalId;
    await h.api("POST", `/bots/packs/install-approvals/${approvalId}/approve`, {});
    const commitRes = await h.api("POST", "/bots/packs/commit", {
      intentId: preview.intentId,
      previewSha256: preview.previewSha256,
      approvalId,
      policyEpoch: 1,
      files: recipeFiles,
    });
    expect(commitRes.status).toBe(200);
    const packBotId = (commitRes.body as { botId: string }).botId;

    const detailBefore = (await h.api("GET", `/bots/${packBotId}`)).body as {
      routines: Array<{ routineId: string; state: string; watchDisabled: boolean }>;
    };
    expect(detailBefore.routines).toHaveLength(1);
    const routineId = detailBefore.routines[0]?.routineId as string;
    expect(detailBefore.routines[0]?.watchDisabled).toBe(true);

    const unpauseRes = await h.api("PATCH", `/bots/${packBotId}/routines/${routineId}`, {
      paused: false,
    });
    expect(unpauseRes.status).toBe(200);
    expect(unpauseRes.body).toEqual({
      routineId,
      state: "active",
      paused: false,
    });

    const detailActive = (await h.api("GET", `/bots/${packBotId}`)).body as {
      routines: Array<{ routineId: string; state: string; watchDisabled: boolean }>;
    };
    expect(detailActive.routines[0]?.watchDisabled).toBe(false);
    expect(detailActive.routines[0]?.state).toBe("enabled");

    const pauseRes = await h.api("PATCH", `/bots/${packBotId}/routines/${routineId}`, {
      paused: true,
    });
    expect(pauseRes.status).toBe(200);
    expect(pauseRes.body).toEqual({
      routineId,
      state: "paused",
      paused: true,
    });

    const missingRoutineRes = await h.api("PATCH", `/bots/${packBotId}/routines/does-not-exist`, {
      paused: false,
    });
    expect(missingRoutineRes.status).toBe(404);

    await h.api("POST", "/bots/estop", { active: true, reason: "test_estop" });
    const estopRunRes = await h.api("POST", `/bots/${botL2.botId}/runs`, { prompt: "blocked" });
    expect(estopRunRes.status).toBe(409);
    expect((estopRunRes.body as { error: { code: string } }).error.code).toBe("E_ESTOP");

    const estopUnpauseRes = await h.api("PATCH", `/bots/${packBotId}/routines/${routineId}`, {
      paused: false,
    });
    expect(estopUnpauseRes.status).toBe(409);
    expect((estopUnpauseRes.body as { error: { code: string } }).error.code).toBe("E_ESTOP");

    await h.api("POST", "/bots/estop", { active: false });
  });

  it("injects Loaded Bots into orchestrator <codeden_status>, lists bots via list_bots, and dispatches both named and nameless requests via dispatch_bot", async () => {
    const h = await startHarness();
    harnesses.push(h);

    const db = h.server.database.client;
    const botStore = new BotStore(db, { skipSchemaInit: true });

    const researchBot = botStore.createBot({
      botId: "bot-auto-research",
      slug: "research-watch-bot",
      displayName: "Research Watch Bot",
      kind: "specialist",
      role: "research_watch",
      soulSha256: sha256Hex("soul-research"),
      autonomyLevel: 2,
      execTier: 1,
      capabilities: [{ capability: "net.fetch.public_https", scopeJson: "{}" }],
    }).bot;

    const opsBot = botStore.createBot({
      botId: "bot-auto-ops",
      slug: "ops-incident-bot",
      displayName: "Ops Incident Bot",
      kind: "specialist",
      role: "ops_incident",
      soulSha256: sha256Hex("soul-ops"),
      autonomyLevel: 2,
      execTier: 1,
      capabilities: [{ capability: "connector.ops.read", scopeJson: "{}" }],
    }).bot;

    const codingBot = botStore.createBot({
      botId: "bot-auto-coding",
      slug: "coding-coordinator-bot",
      displayName: "Coding Coordinator Bot",
      kind: "specialist",
      role: "coding",
      soulSha256: sha256Hex("soul-coding"),
      autonomyLevel: 1,
      execTier: 2,
      capabilities: [{ capability: "af.delegate", scopeJson: "{}" }],
    }).bot;

    const archivedBot = botStore.createBot({
      botId: "bot-auto-archived",
      slug: "archived-bot",
      displayName: "Archived Bot",
      kind: "specialist",
      role: "custom",
      soulSha256: sha256Hex("soul-arch"),
      autonomyLevel: 1,
      execTier: 1,
    }).bot;
    botStore.archiveBot(archivedBot.botId);

    const orchestrator = await h.server.services.orchestration.roles.ensure("orchestrator", null);
    await waitUntil(async () =>
      (await h.detail(orchestrator.id)).session.status === "idle" ? true : undefined,
    );

    const digest = h.server.services.orchestration.digestFor(orchestrator);
    expect(digest).toContain("<codeden_status");
    expect(digest).toContain("Loaded Bots:");
    expect(digest).toContain("Research Watch Bot");
    expect(digest).toContain("Ops Incident Bot");
    expect(digest).toContain("Coding Coordinator Bot");
    expect(digest).not.toContain("Archived Bot");

    const listResult = await h.server.services.tools.call(
      "list_bots",
      {},
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(listResult.isError).toBe(false);
    const listed = JSON.parse(listResult.text) as {
      bots: Array<{
        botId: string;
        slug: string;
        displayName: string;
        role: string;
        state: string;
        autonomyLevel: number;
        capabilities: string[];
      }>;
    };
    expect(listed.bots.map((b) => b.botId).sort()).toEqual([
      codingBot.botId,
      opsBot.botId,
      researchBot.botId,
    ]);
    expect(listed.bots.find((b) => b.botId === researchBot.botId)?.capabilities).toEqual([
      "net.fetch.public_https",
    ]);

    stubLiveProviderOnHarness(h);

    const explicitDispatch = await h.server.services.tools.call(
      "dispatch_bot",
      {
        bot: "Research Watch Bot",
        prompt: "Summarize today's AI framework releases",
      },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(explicitDispatch.isError).toBe(false);
    const explicitJson = JSON.parse(explicitDispatch.text) as {
      dispatched: boolean;
      matchedBy: string;
      bot: { botId: string };
      run: { runId: string; state: string; prompt: string };
    };
    expect(explicitJson.dispatched).toBe(true);
    expect(explicitJson.matchedBy).toBe("explicit");
    expect(explicitJson.bot.botId).toBe(researchBot.botId);
    expect(explicitJson.run.state).toBe("DONE");

    const autoIncidentDispatch = await h.server.services.tools.call(
      "dispatch_bot",
      {
        prompt: "Triage the production outage alert and error telemetry spike",
      },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(autoIncidentDispatch.isError).toBe(false);
    const autoIncidentJson = JSON.parse(autoIncidentDispatch.text) as {
      dispatched: boolean;
      matchedBy: string;
      bot: { botId: string };
      run: { runId: string; state: string };
    };
    expect(autoIncidentJson.dispatched).toBe(true);
    expect(autoIncidentJson.matchedBy).toBe("auto");
    expect(autoIncidentJson.bot.botId).toBe(opsBot.botId);
    expect(autoIncidentJson.run.state).toBe("DONE");

    const autoCodingDispatch = await h.server.services.tools.call(
      "dispatch_bot",
      {
        prompt: "Fix the failing unit test in the repository",
        projectId: h.projectId,
      },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(autoCodingDispatch.isError).toBe(false);
    const autoCodingJson = JSON.parse(autoCodingDispatch.text) as {
      matchedBy: string;
      bot: { botId: string };
      run: { runId: string; state: string };
    };
    expect(autoCodingJson.matchedBy).toBe("auto");
    expect(autoCodingJson.bot.botId).toBe(codingBot.botId);
    expect(autoCodingJson.run.state).toBe("DONE");

    const persistedEvents = h.server.store.listAfter(0, 200);
    const botStatusEvents = persistedEvents.filter((e) => e.type === "bot.status_changed");
    expect(botStatusEvents.length).toBeGreaterThanOrEqual(3);

    await h.api("POST", "/bots/estop", { active: true });
    const estopDispatch = await h.server.services.tools.call(
      "dispatch_bot",
      { prompt: "Research feeds while estopped" },
      {
        role: "orchestrator",
        sessionId: orchestrator.id,
        projectId: null,
        caller: "mcp",
        signal: new AbortController().signal,
      },
    );
    expect(estopDispatch.isError).toBe(true);
    expect(estopDispatch.text).toContain("E_ESTOP");
  });
});
