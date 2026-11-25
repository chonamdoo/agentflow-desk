import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  AfDelegationManager,
  computeApprovalPayloadSha256,
  computeDelegationRequestId,
  SqliteAfDelegationStore,
} from "../../src/bots/af-delegation/af-delegation";
import { BotStore } from "../../src/bots/core/bot-store";
import { FakeHarness } from "../../src/bots/harness/fake-harness";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import { SqliteTriggerDedupStore, TriggerPipeline } from "../../src/bots/routines/trigger-pipeline";
import {
  type BotModelExecutionRequest,
  createFakeHarnessModelExecutor,
  createRunnerBotModelExecutor,
  type ExecuteBotRunLiveResult,
  executeBotRunLive,
} from "../../src/bots/runtime/bot-live-run";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import { SubscriptionManager } from "../../src/bots/subscriptions";
import { OccurrenceOutbox } from "../../src/bots/watches/occurrence-outbox";
import { openDatabase } from "../../src/db/client";
import type { RunnerPort } from "../../src/services/runner-port";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

describe("Working Bots E2E (O7, O10, L11)", () => {
  it("delivers ingress -> subscription -> outbox -> FakeHarness with full instructionsMd, model/binding, allowedMcpTools, and seals deliverable", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const nowMs = 3_000_000;
      const botStore = new BotStore(db);
      botStore.upsertProviderBinding({
        bindingId: "bind-claude-e2e",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });

      const fullInstructions = [
        "# Incident Triage Soul",
        "Always inspect latency histograms and cite root cause without external writes.",
      ].join("\n");

      const bot = botStore.createBot({
        botId: "bot-e2e-1",
        slug: "e2e-ops",
        displayName: "E2E Ops Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex(fullInstructions),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: "bind-claude-e2e",
        capabilities: [
          { capability: "metrics.query", scopeJson: JSON.stringify({ readOnly: true }) },
          { capability: "logs.read", scopeJson: JSON.stringify({ readOnly: true }) },
        ],
      }).bot;

      db.prepare(
        `INSERT INTO p45_install_intents (
          intent_id, owner_id, format, importer_version, bundle_sha256, preview_sha256,
          pack_sha256, pack_json, loss_report_json, findings_json, has_blockers, state,
          provisioned_bot_id, approval_id, expires_at, created_at, updated_at
        ) VALUES (?, ?, 'af_pack', 1, ?, ?, ?, ?, '[]', '[]', 0, 'committed', ?, ?, ?, ?, ?)`,
      ).run(
        "intent-e2e-1",
        "owner-1",
        sha256Hex("bundle"),
        sha256Hex("preview"),
        sha256Hex("pack"),
        JSON.stringify({ instructionsMd: fullInstructions }),
        bot.botId,
        "apr-install-1",
        nowMs + 60_000,
        nowMs,
        nowMs,
      );

      const vault = new MemoryArtifactVault();
      const fakeHarness = new FakeHarness();
      const capturedRequests: BotModelExecutionRequest[] = [];
      const calledTools: string[] = [];

      const modelExecutor = createFakeHarnessModelExecutor({
        harness: fakeHarness,
        allowedProviders: ["claude"],
        availableCapabilities: { mcp: true },
        scriptEvents: [
          {
            type: "tool_call",
            toolName: "metrics.query",
            args: { window: "15m" },
            sideEffect: false,
            tokens: 15,
          },
          {
            type: "assistant_text",
            text: "Observed p99 spike from connection pool saturation.",
            tokens: 20,
          },
          { type: "claim_done", text: "Finished early claim", tokens: 5 },
        ],
        onToolCall: (toolName) => {
          calledTools.push(toolName);
          return { p99Ms: 920 };
        },
        onSessionStarted: ({ request }) => {
          capturedRequests.push(request);
        },
      });

      const outbox = new OccurrenceOutbox(db);
      const dedupStore = new SqliteTriggerDedupStore(db);
      const pipeline = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
      });
      pipeline.registerRoutine({
        routineId: "rt-e2e-watch",
        botId: bot.botId,
        instruction: "Analyze incoming latency alert",
        authorityCeiling: 2,
        state: "enabled",
      });

      const subs = new SubscriptionManager(pipeline);
      const sub = subs.open({
        subscriptionId: "sub-e2e-watch",
        botId: bot.botId,
        routineId: "rt-e2e-watch",
        source: "watch",
      });

      const pushRes = await sub.push({
        triggerId: "trig-e2e-1",
        dedupKey: "alert-001",
        payloadText: "p99 latency exceeded 800ms",
      });
      expect(pushRes.delivered).toBe(true);

      const runHolder: { result: ExecuteBotRunLiveResult | null } = { result: null };
      const driver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs + 10 },
        subscriptions: subs,
        onOccurrenceClaimed: async (item) => {
          const res = await executeBotRunLive({
            db,
            botId: item.occurrence.botId,
            prompt: "Investigate p99 latency alert from watch",
            actorId: "watch-trigger",
            vault,
            modelExecutor,
          });
          runHolder.result = res;
          return res.ok ? "completed" : "failed";
        },
      });

      const drain = await driver.drainOnce();
      expect(drain.completedDeliveries).toBe(1);
      const liveRunResult = runHolder.result;
      expect(liveRunResult?.ok).toBe(true);
      if (liveRunResult?.ok) {
        expect(liveRunResult.run.state).toBe("DONE");
        expect(liveRunResult.run.summary).toContain("connection pool saturation");
        const rt = new BotRunRuntime(db, {
          vault,
          skipSchemaInit: true,
          approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
        });
        const events = rt.listRunEvents(liveRunResult.run.runId).map((e) => e.type);
        expect(events).toContain("deliverable.sealed");
      }

      expect(capturedRequests).toHaveLength(1);
      expect(capturedRequests[0]?.instructionsMd).toBe(fullInstructions);
      expect(capturedRequests[0]?.binding?.model).toBe("claude-sonnet-4-5");
      expect(capturedRequests[0]?.allowedMcpTools).toEqual(["logs.read", "metrics.query"]);
      expect(calledTools).toEqual(["metrics.query"]);
    } finally {
      opened.close();
    }
  });

  it("fails closed with provider_binding_mismatch and capability_unavailable without silent fallback", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const botStore = new BotStore(db);
      botStore.upsertProviderBinding({
        bindingId: "bind-codex",
        harness: "codex",
        model: "gpt-5-codex",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = botStore.createBot({
        botId: "bot-failclosed",
        slug: "failclosed-bot",
        displayName: "Fail Closed Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-fc"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: "bind-codex",
        capabilities: [{ capability: "repo.read", scopeJson: "{}" }],
      }).bot;

      let oneShotCalls = 0;
      const runner: RunnerPort = {
        isConnected: () => true,
        runnerId: () => "r-1",
        providers: () => [
          {
            id: "claude",
            displayName: "claude",
            capabilities: {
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
            },
            models: [{ id: "claude-sonnet", label: "claude", efforts: [], isDefault: true }],
          },
          {
            id: "codex",
            displayName: "codex",
            capabilities: {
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
              mcp: false,
              skills: false,
            },
            models: [{ id: "gpt-5-codex", label: "codex", efforts: [], isDefault: true }],
          },
        ],
        mcpProxyUrl: () => null,
        waitForConnection: async () => true,
        request: async () => {
          oneShotCalls += 1;
          return { text: "unexpected", model: "claude-sonnet" } as never;
        },
      };

      const executor = createRunnerBotModelExecutor(runner);
      const mismatchRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Check binding",
        actorId: "owner-1",
        modelExecutor: executor,
        expectedBinding: { harness: "claude-code", model: "claude-sonnet-4-5" },
      });
      expect(mismatchRes.ok).toBe(false);
      if (!mismatchRes.ok) {
        expect(mismatchRes.code).toBe("provider_binding_mismatch");
      }

      const unavailCapRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Run MCP tool",
        actorId: "owner-1",
        modelExecutor: executor,
        allowedMcpTools: ["repo.read"],
      });
      expect(unavailCapRes.ok).toBe(false);
      if (!unavailCapRes.ok) {
        expect(unavailCapRes.code).toBe("capability_unavailable");
      }

      expect(oneShotCalls).toBe(0);
    } finally {
      opened.close();
    }
  });

  it("executes coding delegation strictly via af_delegations + uuidv5 + origin bot:<stepId>, completing only on run.done (L11, O7)", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const nowMs = 4_000_000;
      const botStore = new BotStore(db);
      const bot = botStore.createBot({
        botId: "bot-coder-1",
        slug: "coder-1",
        displayName: "Coder Bot",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("soul-coder"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const afCallsLog: Array<{ op: string; requestId?: string; origin?: string }> = [];
      let remoteRunDone = false;

      const delegationStore = new SqliteAfDelegationStore(db);
      const delegationManager = new AfDelegationManager({
        store: delegationStore,
        now: () => nowMs,
        controlBridge: {
          async submitRun(input) {
            afCallsLog.push({
              op: "start",
              requestId: input.requestId,
              origin: `bot:${input.stepId}`,
            });
            return { afRunId: "af-run-101" };
          },
          async readRunStatus(afRunId) {
            afCallsLog.push({ op: "status" });
            return {
              afRunId,
              repoId: "repo-desk",
              fresh: true,
              state: remoteRunDone ? "done" : "running",
              baseCommit: "1".repeat(40),
              headCommitSha: "2".repeat(40),
              runDoneEventSha256: remoteRunDone ? sha256Hex("run.done") : undefined,
              diffSnapshot: "diff --git a/a.ts b/a.ts",
              evidence: remoteRunDone
                ? {
                    diffSummary: "1 file changed",
                    scopeExecOutputSha256: sha256Hex("scope"),
                  }
                : undefined,
            };
          },
        },
        tamperGate: {
          async evaluate(input) {
            return {
              passed: true,
              baseCommit: input.baseCommit ?? "1".repeat(40),
              headCommit: input.headCommit,
              ruleVersion: "v1",
              resultSha256: sha256Hex("tamper-ok"),
            };
          },
        },
      });

      const taintedRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Fix bug from webhook",
        actorId: "webhook",
        codingDelegation: {
          manager: delegationManager,
          repoId: "repo-desk",
          allowedRepoIds: ["repo-desk"],
          task: "Fix null deref",
          acceptance: "Unit test passes",
          taint: 1,
        },
      });
      expect(taintedRes.ok).toBe(true);
      if (taintedRes.ok) {
        expect(taintedRes.run.state).toBe("NEEDS_YOU");
      }
      expect(afCallsLog).toHaveLength(0);

      const taskSha = computeApprovalPayloadSha256({
        repoId: "repo-desk",
        task: "Fix null deref",
        acceptance: "Unit test passes",
      });
      delegationManager.registerOwnerApproval({
        approvalId: "apr-code-1",
        botId: bot.botId,
        repoId: "repo-desk",
        taskSha256: taskSha,
      });

      remoteRunDone = true;
      const doneRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Fix bug with approval",
        actorId: "owner-1",
        codingDelegation: {
          manager: delegationManager,
          repoId: "repo-desk",
          allowedRepoIds: ["repo-desk"],
          task: "Fix null deref",
          acceptance: "Unit test passes",
          taint: 1,
          ownerApprovalId: "apr-code-1",
        },
      });
      expect(doneRes.ok).toBe(true);
      if (doneRes.ok) {
        expect(doneRes.run.state).toBe("DONE");
        expect(doneRes.run.summary).toContain("run.done");
      }

      const row = db
        .prepare("SELECT request_id, step_id, status FROM af_delegations WHERE bot_id = ?")
        .get(bot.botId) as { request_id: string; step_id: string; status: string };
      expect(row.status).toBe("DONE_VERIFIED");
      expect(row.request_id).toBe(
        computeDelegationRequestId(doneRes.ok ? doneRes.run.runId : "", row.step_id),
      );
      expect(afCallsLog[0]?.origin).toBe(`bot:${row.step_id}`);
      expect(afCallsLog.some((c) => c.op === "abort")).toBe(false);
    } finally {
      opened.close();
    }
  });
});
