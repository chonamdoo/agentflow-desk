import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import {
  AfDelegationManager,
  computeAfRunArtifactSha256,
  computeApprovalPayloadSha256,
  computeDelegationRequestId,
  SqliteAfDelegationStore,
} from "../../src/bots/af-delegation/af-delegation";
import { DESK_SERVER_LOCK_FILENAME } from "../../src/bots/backup/backup-constants-and-schemas";
import {
  createEncryptedBackup,
  restoreEncryptedBackup,
} from "../../src/bots/backup/encrypted-backup";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
  mapApprovalRow,
} from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import { FakeHarness } from "../../src/bots/harness/fake-harness";
import {
  createBotPlatformWiring,
  recoverBotPlatformOnBoot,
} from "../../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import { MemoryArtifactVault } from "../../src/bots/receipts/receipt-validators";
import { SqliteTriggerDedupStore, TriggerPipeline } from "../../src/bots/routines/trigger-pipeline";
import {
  type BotModelExecutionRequest,
  createFakeHarnessModelExecutor,
  createRunnerBotModelExecutor,
  createRunnerBotModelExecutorForBot,
  executeBotRunLive,
  resolveBotAllowedMcpTools,
} from "../../src/bots/runtime/bot-live-run";
import { BotRunRuntime, computeNeedsYouResumePayloadSha256 } from "../../src/bots/runtime/run-fsm";
import { SubscriptionManager } from "../../src/bots/subscriptions";
import { OccurrenceOutbox } from "../../src/bots/watches/occurrence-outbox";
import { WatchEvaluator } from "../../src/bots/watches/watch-evaluator";
import { openDatabase } from "../../src/db/client";
import { acquireDeskServerLock, startServer } from "../../src/server";
import type { RunnerPort } from "../../src/services/runner-port";
import { removeTree } from "../support/remove-tree";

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

      db.prepare(
        `INSERT INTO bot_watch_cursors (
           watch_id, bot_id, routine_id, baseline_recorded, change_seq,
           last_digest_sha256, watermark_json, consecutive_errors,
           needs_you_card_id, watch_disabled, updated_at
         ) VALUES ('w-e2e-watch', ?, 'rt-e2e-watch', 1, 0, NULL, '{}', 0, NULL, 0, ?)`,
      ).run(bot.botId, nowMs);

      const pushRes = await sub.push({
        triggerId: "trig-e2e-1",
        dedupKey: "alert-001",
        payloadText: "p99 latency exceeded 800ms",
      });
      expect(pushRes.delivered).toBe(true);

      const driver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs + 10 },
        subscriptions: subs,
        vault,
        modelExecutor,
      });

      const drain = await driver.drainOnce();
      expect(drain.completedDeliveries).toBe(1);
      const occ = db
        .prepare("SELECT run_id, state FROM bot_occurrences WHERE bot_id = ?")
        .get(bot.botId) as { run_id: string; state: string };
      expect(occ.state).toBe("completed");
      const rt = new BotRunRuntime(db, {
        vault,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      const doneRun = rt.getRun(occ.run_id);
      expect(doneRun?.state).toBe("DONE");
      const events = rt.listRunEvents(occ.run_id).map((e) => e.type);
      expect(events).toContain("deliverable.sealed");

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

  it("delivers production TriggerPipeline -> outbox -> server restart -> FakeHarness -> deliverable -> Work Board (O10)", async () => {
    const dataDir = mkdtempSync(join(tmpdir(), "af-o10-prod-"));
    const token = "b".repeat(64);
    try {
      const server1 = await startServer({
        port: 0,
        dataDir,
        token,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
      });
      let occurrenceId = "";
      let expectedRunId = "";
      try {
        const botStore = new BotStore(server1.database.client);
        const instructions = "# Production Watch Ops\nSummarize latency incidents cleanly.";
        botStore.createBot({
          botId: "bot-o10-prod",
          slug: "o10-prod",
          displayName: "O10 Prod Bot",
          kind: "specialist",
          role: "ops",
          soulSha256: sha256Hex(instructions),
          autonomyLevel: 2,
          execTier: 1,
          capabilities: [{ capability: "metrics.query", scopeJson: "{}" }],
        });
        server1.database.client
          .prepare(
            `INSERT INTO bot_watch_cursors (
               watch_id, bot_id, routine_id, baseline_recorded, change_seq,
               last_digest_sha256, watermark_json, consecutive_errors,
               needs_you_card_id, watch_disabled, updated_at
             ) VALUES ('w-o10', 'bot-o10-prod', 'rt-o10', 1, 0, NULL, '{}', 0, NULL, 0, ?)`,
          )
          .run(Date.now());
        server1.botPlatform?.triggerPipeline.registerRoutine({
          routineId: "rt-o10",
          botId: "bot-o10-prod",
          instruction: "Inspect production latency spike",
          authorityCeiling: 2,
          state: "enabled",
        });
        const sub = server1.botPlatform?.subscriptions.open({
          subscriptionId: "sub-o10",
          botId: "bot-o10-prod",
          routineId: "rt-o10",
          source: "watch",
        });
        expect(sub).toBeDefined();
        if (!sub) throw new Error("Expected subscription to open");
        server1.botRunDriver?.stop();
        const pushRes = await sub.push({
          triggerId: "trig-o10-1",
          dedupKey: "o10-key-1",
          payloadText: "p99 rose above 950ms",
        });
        expect(pushRes.delivered).toBe(true);
        const occRow = server1.database.client
          .prepare(
            "SELECT occurrence_id, run_id, state, taint FROM bot_occurrences WHERE bot_id = ?",
          )
          .get("bot-o10-prod") as {
          occurrence_id: string;
          run_id: string;
          state: string;
          taint: number;
        };
        expect(occRow.state).toBe("pending");
        expect(occRow.taint).toBe(1);
        occurrenceId = occRow.occurrence_id;
        expectedRunId = occRow.run_id;
      } finally {
        await server1.close();
      }

      const fakeHarness = new FakeHarness();
      const fakeExecutor = createFakeHarnessModelExecutor({
        harness: fakeHarness,
        availableCapabilities: { mcp: true },
        scriptEvents: [
          {
            type: "tool_call",
            toolName: "metrics.query",
            args: { window: "5m" },
            sideEffect: false,
            tokens: 10,
          },
          {
            type: "assistant_text",
            text: "Recovered after restart: pool saturation caused p99 latency.",
            tokens: 15,
          },
        ],
      });
      const server2 = await startServer({
        port: 0,
        dataDir,
        token,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
      });
      try {
        expect(server2.botRunDriver).toBeDefined();
        if (!server2.botRunDriver) throw new Error("Expected botRunDriver");
        server2.botRunDriver.setModelExecutor(fakeExecutor);
        const drain = await server2.botRunDriver.drainOnce();
        expect(drain.completedDeliveries).toBe(1);

        const occAfter = server2.database.client
          .prepare("SELECT state, run_id FROM bot_occurrences WHERE occurrence_id = ?")
          .get(occurrenceId) as { state: string; run_id: string };
        expect(occAfter.state).toBe("completed");
        expect(occAfter.run_id).toBe(expectedRunId);

        const boardRes = await fetch(`${server2.url}/api/bots/board`, {
          headers: { Authorization: `Bearer ${token}` },
        });
        expect(boardRes.status).toBe(200);
        const boardJson = (await boardRes.json()) as {
          rows: Array<{ runId?: string; botRunState?: string; deliverableSealed?: boolean }>;
        };
        const matched = boardJson.rows.find((r) => r.runId === expectedRunId);
        expect(matched).toBeDefined();
        expect(matched?.botRunState).toBe("DONE");
        expect(matched?.deliverableSealed).toBe(true);
      } finally {
        await server2.close();
      }
    } finally {
      await removeTree(dataDir);
    }
  });

  it("consumes post_restore_sanitized once across boots and preserves post-restore approvals (B04)", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "af-b04-"));
    const srcDir = join(workDir, "src");
    const restoreDir = join(workDir, "restored");
    const outDir = join(workDir, "out");
    mkdirSync(srcDir, { recursive: true });
    mkdirSync(restoreDir, { recursive: true });
    mkdirSync(outDir, { recursive: true });
    const bundlePath = join(outDir, "b04.afbk");
    try {
      const srcDbPath = join(srcDir, "desk.db");
      const srcOpened = openDatabase(srcDbPath);
      const now = 2_000_000;
      const botStore = new BotStore(srcOpened.client);
      botStore.createBot({
        botId: "bot-b04",
        slug: "b04-bot",
        displayName: "B04 Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("b04-soul"),
        autonomyLevel: 2,
        execTier: 1,
      });
      srcOpened.client
        .prepare(
          `INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
           VALUES ('run-b04-live', 'bot-b04', 'custom', 'chain-b04', 'owner', 0, 2, 1, 'RUNNING', 5000, ?, ?)`,
        )
        .run(now, now);
      createApprovalRequestRecord(
        srcOpened.client,
        {
          approvalId: "apr-pre-restore",
          botId: "bot-b04",
          runId: "run-b04-live",
          actionId: "step-1",
          actionClass: "write_external",
          payloadSha256: sha256Hex("pre"),
          ttlSec: 300,
        },
        now,
      );
      srcOpened.close();

      await createEncryptedBackup({
        sourceDir: srcDir,
        outputFilePath: bundlePath,
        passphrase: "b04-passphrase-value-check",
      });
      await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreDir,
        passphrase: "b04-passphrase-value-check",
      });

      const restoredOpened = openDatabase(join(restoreDir, "desk.db"));
      try {
        const preRun = restoredOpened.client
          .prepare("SELECT state FROM bot_runs WHERE run_id = 'run-b04-live'")
          .get() as { state: string };
        expect(preRun.state).toBe("NEEDS_YOU");
        const preApr = restoredOpened.client
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'apr-pre-restore'")
          .get() as { status: string };
        expect(preApr.status).toBe("void");

        const platform = createBotPlatformWiring({
          db: restoredOpened.client,
          homeDir: restoreDir,
          runners: { home: () => undefined } as never,
        });
        recoverBotPlatformOnBoot({
          db: restoredOpened.client,
          homeDir: restoreDir,
          extensionHost: platform.extensionHost,
          mcpTasksRuntime: platform.mcpTasksRuntime,
        });

        const markerAfterBoot1 = restoredOpened.client
          .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'")
          .get() as { value: string } | undefined;
        expect(markerAfterBoot1?.value).toBe("0");

        createApprovalRequestRecord(
          restoredOpened.client,
          {
            approvalId: "apr-post-restore",
            botId: "bot-b04",
            runId: "run-b04-live",
            actionId: "step-2",
            actionClass: "write_external",
            payloadSha256: sha256Hex("post"),
            ttlSec: 300,
          },
          now + 10_000,
        );

        recoverBotPlatformOnBoot({
          db: restoredOpened.client,
          homeDir: restoreDir,
          extensionHost: platform.extensionHost,
          mcpTasksRuntime: platform.mcpTasksRuntime,
        });

        const postAprRow = restoredOpened.client
          .prepare("SELECT * FROM bot_approvals WHERE approval_id = 'apr-post-restore'")
          .get() as Record<string, unknown>;
        expect(mapApprovalRow(postAprRow).status).toBe("pending");
      } finally {
        restoredOpened.close();
      }
    } finally {
      await removeTree(workDir);
    }
  });

  it("enforces strict tool intersection, fail-closed empty allowlist, and capability confirmation (B10)", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const botStore = new BotStore(db);
      botStore.upsertProviderBinding({
        bindingId: "bind-b10",
        harness: "claude-code",
        model: "claude-sonnet-4-5",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      });
      const bot = botStore.createBot({
        botId: "bot-b10",
        slug: "b10-bot",
        displayName: "B10 Bot",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("b10-soul"),
        autonomyLevel: 2,
        execTier: 1,
        bindingId: "bind-b10",
        capabilities: [
          { capability: "metrics.query", scopeJson: "{}" },
          { capability: "metrics.write", scopeJson: "{}" },
          { capability: "logs.read", scopeJson: "{}" },
        ],
      }).bot;
      db.prepare(
        `INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref)
         VALUES (?, 'metrics', ?, 1, NULL)`,
      ).run(bot.botId, sha256Hex("manifest"));
      db.prepare(
        `INSERT INTO bot_skill_catalog (
           bot_id, skill_id, git_commit, tree_sha256, name, description,
           triggers_json, allowed_tools_json, version, manifest_json,
           instructions_bytes, origin, pinned_by, pinned_at
         ) VALUES (?, 'sk-b10', ?, ?, 'B10 Skill', 'Tool test', '[]', ?, '1.0.0', '[]', 16, 'owner', 'owner', 1000)`,
      ).run(
        bot.botId,
        "a".repeat(40),
        sha256Hex("skill"),
        JSON.stringify(["metrics.query", "metrics.write", "slack.post"]),
      );

      expect(resolveBotAllowedMcpTools(db, bot.botId)).toEqual(["metrics.query"]);
      expect(resolveBotAllowedMcpTools(db, bot.botId, ["slack.post"])).toEqual([]);

      const harness = new FakeHarness();
      const executor = createFakeHarnessModelExecutor({
        harness,
        allowedProviders: ["claude"],
        availableCapabilities: { mcp: true },
        scriptEvents: [
          { type: "tool_call", toolName: "slack.post", args: {}, sideEffect: true, tokens: 5 },
          { type: "assistant_text", text: "should not reach", tokens: 5 },
        ],
      });
      const deniedToolRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Try ungranted slack.post",
        actorId: "owner-1",
        allowedMcpTools: ["slack.post"],
        modelExecutor: executor,
      });
      expect(deniedToolRes.ok).toBe(false);
      if (!deniedToolRes.ok) {
        expect(deniedToolRes.code).toBe("capability_unavailable");
      }

      const runnerWithoutCaps: RunnerPort = {
        isConnected: () => true,
        runnerId: () => "r-nocaps",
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
              mcp: false,
              skills: false,
            },
            models: [{ id: "claude-sonnet-4-5", label: "claude", efforts: [], isDefault: true }],
          },
        ],
        mcpProxyUrl: () => null,
        waitForConnection: async () => true,
        request: async () => ({ text: "unused", model: "claude-sonnet-4-5" }) as never,
      };
      const runnerExec = createRunnerBotModelExecutor(runnerWithoutCaps);
      const unconfirmedRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Check required capability rejection",
        actorId: "owner-1",
        modelExecutor: runnerExec,
        requiredCapabilities: ["mcp"],
      });
      expect(unconfirmedRes.ok).toBe(false);
      if (!unconfirmedRes.ok) {
        expect(unconfirmedRes.code).toBe("capability_unavailable");
      }
    } finally {
      opened.close();
    }
  });

  it("pauses automation coding delegations at Needs you, polls WAITING_DELEGATION to run.done, and stores canonical 8-field AfRunReceipt digest (B11)", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const nowMs = 5_000_000;
      const botStore = new BotStore(db);
      const bot = botStore.createBot({
        botId: "bot-b11",
        slug: "b11-coder",
        displayName: "B11 Coder",
        kind: "specialist",
        role: "coding_coordinator",
        soulSha256: sha256Hex("b11-soul"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;
      const outbox = new OccurrenceOutbox(db);
      const occ = outbox.enqueueOccurrenceAtomic({
        botId: bot.botId,
        routineId: "rt-b11",
        routineRev: 1,
        source: "schedule",
        externalOccurrenceKey: "b11-tick-1",
        taint: 0,
        authorityCeiling: 2,
        payload: { prompt: "Fix failing test" },
        nowMs,
      });

      let remoteDone = false;
      const afRequests: Array<{ requestId: string }> = [];
      const delegationManager = new AfDelegationManager({
        store: new SqliteAfDelegationStore(db),
        now: () => nowMs,
        controlBridge: {
          async submitRun(input) {
            afRequests.push({ requestId: input.requestId });
            return { afRunId: "af-run-b11" };
          },
          async readRunStatus(afRunId) {
            return {
              afRunId,
              repoId: "repo-b11",
              fresh: true,
              state: remoteDone ? "done" : "running",
              baseCommit: "1".repeat(40),
              headCommitSha: "3".repeat(40),
              runDoneEventSha256: remoteDone ? sha256Hex("b11-run-done") : undefined,
              diffSnapshot: "diff --git a/x.ts b/x.ts",
              evidence: remoteDone
                ? {
                    diffSummary: "fixed x.ts",
                    scopeExecOutputSha256: sha256Hex("b11-scope"),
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
              resultSha256: sha256Hex("b11-tamper"),
            };
          },
        },
      });

      const pausedRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Automated scheduled fix",
        actorId: "schedule",
        now: () => nowMs,
        codingDelegation: {
          manager: delegationManager,
          repoId: "repo-b11",
          allowedRepoIds: ["repo-b11"],
          task: "Fix flaky unit test",
          acceptance: "Tests pass",
          runId: occ.runId,
          occurrenceId: occ.occurrenceId,
          routineId: "rt-b11",
        },
      });
      expect(pausedRes.ok).toBe(true);
      if (pausedRes.ok) {
        expect(pausedRes.run.state).toBe("NEEDS_YOU");
      }
      expect(afRequests).toHaveLength(0);

      const stepRow = db
        .prepare("SELECT step_id FROM bot_run_steps WHERE run_id = ? AND kind = 'af_delegate'")
        .get(occ.runId) as { step_id: string };
      const pausedRunRow = db
        .prepare("SELECT last_event_seq, last_event_sha256 FROM bot_runs WHERE run_id = ?")
        .get(occ.runId) as { last_event_seq: number; last_event_sha256: string };
      createApprovalRequestRecord(
        db,
        {
          approvalId: "apr-b11-resume",
          botId: bot.botId,
          runId: occ.runId,
          actionId: "resume",
          actionClass: "resume_run",
          reversible: true,
          tainted: false,
          payloadSha256: computeNeedsYouResumePayloadSha256({
            runId: occ.runId,
            to: "RUNNING",
            lastEventSeq: pausedRunRow.last_event_seq,
            lastEventSha256: pausedRunRow.last_event_sha256,
          }),
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(db, "apr-b11-resume", {
        approvedBy: "owner-1",
        channel: "desktop",
        nowMs,
      });
      const taskSha = computeApprovalPayloadSha256({
        repoId: "repo-b11",
        task: "Fix flaky unit test",
        acceptance: "Tests pass",
      });
      delegationManager.registerOwnerApproval({
        approvalId: "apr-b11-owner",
        botId: bot.botId,
        repoId: "repo-b11",
        taskSha256: taskSha,
      });

      const waitingRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Automated scheduled fix",
        actorId: "owner-1",
        now: () => nowMs,
        codingDelegation: {
          manager: delegationManager,
          repoId: "repo-b11",
          allowedRepoIds: ["repo-b11"],
          task: "Fix flaky unit test",
          acceptance: "Tests pass",
          runId: occ.runId,
          stepId: stepRow.step_id,
          occurrenceId: occ.occurrenceId,
          ownerApprovalId: "apr-b11-owner",
          resumeApprovalId: "apr-b11-resume",
        },
      });
      expect(waitingRes.ok).toBe(true);
      if (waitingRes.ok) {
        expect(waitingRes.run.state).toBe("WAITING_DELEGATION");
      }
      expect(afRequests[0]?.requestId).toBe(computeDelegationRequestId(occ.runId, stepRow.step_id));

      remoteDone = true;
      const driver = new P45RunDriver({
        db,
        delegationManager,
        clock: { nowMs: () => nowMs + 1000 },
      });
      await driver.drainOnce();

      const finalRun = db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(occ.runId) as {
        state: string;
      };
      expect(finalRun.state).toBe("DONE");

      const delivRow = db
        .prepare("SELECT artifact_sha256 FROM bot_deliverables WHERE run_id = ?")
        .get(occ.runId) as { artifact_sha256: string };
      const delegRecord = db
        .prepare("SELECT receipt_json FROM af_delegations WHERE run_id = ?")
        .get(occ.runId) as { receipt_json: string };
      const parsedReceipt = JSON.parse(delegRecord.receipt_json) as {
        stepId: string;
        afRunId: string;
        repoId: string;
        headCommitSha: string;
        runDoneEventSha256: string;
        tamperVerdictSha256: string;
        scopeExecOutputSha256: string;
        compositeArtifactSha256: string;
        artifactSha256: string;
      };
      expect(delivRow.artifact_sha256).toBe(
        computeAfRunArtifactSha256({
          stepId: parsedReceipt.stepId,
          afRunId: parsedReceipt.afRunId,
          repoId: parsedReceipt.repoId,
          headCommitSha: parsedReceipt.headCommitSha,
          runDoneEventSha256: parsedReceipt.runDoneEventSha256,
          tamperVerdictSha256: parsedReceipt.tamperVerdictSha256,
          scopeExecOutputSha256: parsedReceipt.scopeExecOutputSha256,
          compositeArtifactSha256: parsedReceipt.compositeArtifactSha256,
        }),
      );
      const verificationRow = db
        .prepare(
          "SELECT git_sha, verified_scope_json FROM bot_verification_receipts WHERE run_id = ?",
        )
        .get(occ.runId) as
        | { readonly git_sha: string; readonly verified_scope_json: string }
        | undefined;
      expect(verificationRow?.git_sha).toBe(parsedReceipt.headCommitSha);
      expect(JSON.parse(verificationRow?.verified_scope_json ?? "[]")).toEqual([
        expect.objectContaining({
          check: `af_run:${parsedReceipt.afRunId}`,
          result: "done_verified",
          gitSha: parsedReceipt.headCommitSha.slice(0, 12),
        }),
      ]);
    } finally {
      opened.close();
    }
  });

  it("registers MCP endpoint capabilities and reclaims dead-PID desk.server.lock safely while blocking live owners (B08, M18)", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "af-m18-b08-"));
    try {
      const opened = openDatabase(":memory:");
      try {
        const wiring = createBotPlatformWiring({
          db: opened.client,
          homeDir: workDir,
          runners: { home: () => undefined } as never,
        });
        wiring.registerMcpEndpoint("srv-b08", {
          url: "https://mcp.example.com/rpc",
          protocolVersion: "2026-07-28",
          sessionId: "sess-b08",
          capabilities: {
            tools: {},
            extensions: { "io.modelcontextprotocol/skills": {} },
          },
        });
        expect(wiring.outboundMcpClient.getServerConfig("srv-b08").sessionId).toBe("sess-b08");
        expect(wiring.nativeSkillServerIds.has("srv-b08")).toBe(true);
      } finally {
        opened.close();
      }

      const staleHome = join(workDir, "stale-home");
      const srcHome = join(workDir, "src-home");
      const restoreTarget = join(workDir, "restore-target");
      const bundleDir = join(workDir, "bundle-out");
      mkdirSync(staleHome, { recursive: true });
      mkdirSync(srcHome, { recursive: true });
      mkdirSync(restoreTarget, { recursive: true });
      mkdirSync(bundleDir, { recursive: true });
      const srcDb = openDatabase(join(srcHome, "desk.db"));
      srcDb.close();
      const bundlePath = join(bundleDir, "m18.afbk");
      await createEncryptedBackup({
        sourceDir: srcHome,
        outputFilePath: bundlePath,
        passphrase: "m18-passphrase-check-1234",
      });

      const staleLockPath = join(staleHome, DESK_SERVER_LOCK_FILENAME);
      writeFileSync(staleLockPath, "999999\n");

      const handle = await acquireDeskServerLock(staleHome);
      expect(existsSync(staleLockPath)).toBe(true);
      await expect(acquireDeskServerLock(staleHome)).rejects.toThrow(/exclusive server lock/i);
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bundlePath,
          targetDir: restoreTarget,
          passphrase: "m18-passphrase-check-1234",
          liveHomeDir: staleHome,
        }),
      ).rejects.toThrow(/exclusive server lock/i);
      await handle.release();
      expect(existsSync(staleLockPath)).toBe(false);

      writeFileSync(staleLockPath, "999999\n");
      const restored = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreTarget,
        passphrase: "m18-passphrase-check-1234",
        liveHomeDir: staleHome,
      });
      expect(restored.restoredFileCount).toBeGreaterThan(0);
      expect(existsSync(staleLockPath)).toBe(false);
    } finally {
      await removeTree(workDir);
    }
  });

  it("drives real startServer HTTP -> WatchEvaluator -> SubscriptionManager -> P45RunDriver -> sealed deliverable + bot_verification_receipts + Work Board + /mcp roundtrip (O10, B07, B09, M11, M13)", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "af-o10-server-"));
    const token = "f".repeat(64);
    const server = await startServer({
      port: 0,
      dataDir: homeDir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
    });
    try {
      const botPlatform = server.botPlatform;
      const botRunDriver = server.botRunDriver;
      if (!botPlatform || !botRunDriver) {
        throw new Error("Expected botPlatform and botRunDriver to be initialized on startServer");
      }
      expect(botPlatform.outboundMcpClient.getServerConfig("desk").url).toBe(`${server.url}/mcp`);
      expect(
        botPlatform.outboundMcpClient.getServerConfig("desk").capabilities?.extensions,
      ).toBeUndefined();
      expect(botPlatform.nativeSkillServerIds.has("desk")).toBe(false);

      const deskDiscover = await botPlatform.outboundMcpClient.discover("desk");
      expect(deskDiscover.protocolVersion).toBe("2026-07-28");

      const authHeaders = {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      };
      const soulInstructions = "# Production Watch Triage Soul\nSummarize item deltas concisely.";
      const createRes = await fetch(`${server.url}/api/bots`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          botId: "bot_o10_prod",
          slug: "o10-prod-bot",
          displayName: "O10 Prod Bot",
          kind: "specialist",
          role: "ops",
          instructionsMd: soulInstructions,
          autonomyLevel: 1,
          execTier: 1,
          capabilities: [{ capability: "logs.read" }],
        }),
      });
      expect(createRes.status).toBe(201);

      const nowMs = Date.now();
      server.database.client
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, ?, NULL, 0, 'enabled')",
        )
        .run("rt_o10_watch", "bot_o10_prod");

      const harness = new FakeHarness();
      const capturedPrompts: string[] = [];
      const capturedInstructions: Array<string | undefined> = [];
      botRunDriver.setModelExecutor(() =>
        createFakeHarnessModelExecutor({
          harness,
          allowedProviders: ["claude"],
          scriptEvents: [
            {
              type: "assistant_text",
              text: "Triage report: item_2 spiked in watch delta.",
              tokens: 18,
            },
          ],
          onSessionStarted: ({ request }) => {
            capturedPrompts.push(request.prompt);
            capturedInstructions.push(request.instructionsMd);
          },
        }),
      );

      let feedItems: Array<{ id: string; score: number }> = [{ id: "item_1", score: 10 }];
      const outbox = new OccurrenceOutbox(server.database.client);
      const watchEval = new WatchEvaluator({
        outbox,
        subscriptions: botPlatform.subscriptions,
        pipeline: botPlatform.triggerPipeline,
        fetcher: {
          fetchText: () => JSON.stringify({ items: feedItems }),
        },
        onCreateNeedsYouCard: () => undefined,
      });
      const spec = {
        watchId: "watch_o10",
        botId: "bot_o10_prod",
        routineId: "rt_o10_watch",
        routineRev: 1,
        sourceUrl: "https://telemetry.example.com/feed.json",
        jsonPointer: "/items",
        itemKeyPointer: "/id",
        maxDepth: 16,
        maxWatermarkItems: 100,
        maxDeltaBytes: 8192,
        authorityCeiling: 1,
      };
      const baseRes = await watchEval.evaluateTick(spec, nowMs + 100);
      expect(baseRes.outcome).toBe("baseline_recorded");

      feedItems = [
        { id: "item_1", score: 10 },
        { id: "item_2", score: 999 },
      ];
      const changedRes = await watchEval.evaluateTick(spec, nowMs + 200);
      expect(changedRes.outcome).toBe("changed");
      if (changedRes.outcome !== "changed") return;

      await botRunDriver.drainOnce();

      expect(capturedInstructions[0]).toBe(soulInstructions);
      expect(capturedPrompts[0]).toContain("item_2");

      const boardRes = await fetch(`${server.url}/api/bots/bot_o10_prod`, {
        headers: { authorization: `Bearer ${token}` },
      });
      expect(boardRes.status).toBe(200);
      const boardJson = (await boardRes.json()) as {
        readonly instructionsMd?: string | null;
        readonly deliverables?: ReadonlyArray<{
          readonly runId: string;
          readonly receiptState: string;
        }>;
      };
      expect(boardJson.instructionsMd).toBe(soulInstructions);
      expect(
        boardJson.deliverables?.some(
          (d) => d.runId === changedRes.runId && d.receiptState === "SEALED",
        ),
      ).toBe(true);

      const runsRes = await fetch(`${server.url}/api/bots/bot_o10_prod/runs`, {
        headers: { authorization: `Bearer ${token}` },
      });
      expect(runsRes.status).toBe(200);
      const runsJson = (await runsRes.json()) as {
        readonly runs?: ReadonlyArray<{ readonly runId: string; readonly state: string }>;
      };
      expect(runsJson.runs?.some((r) => r.runId === changedRes.runId && r.state === "DONE")).toBe(
        true,
      );

      const workBoardRes = await fetch(`${server.url}/api/bots/board`, {
        headers: { authorization: `Bearer ${token}` },
      });
      expect(workBoardRes.status).toBe(200);

      const receiptRow = server.database.client
        .prepare(
          "SELECT git_sha, verified_scope_json FROM bot_verification_receipts WHERE run_id = ?",
        )
        .get(changedRes.runId) as
        | { readonly git_sha: string; readonly verified_scope_json: string }
        | undefined;
      expect(receiptRow).toBeUndefined();

      await botPlatform.mcpTasksRuntime.startTaskFromToolResult({
        serverId: "desk",
        botId: "bot_o10_prod",
        runId: changedRes.runId,
        stepId: "step_mcp_b07",
        toolName: "logs.read",
        routeMode: "native",
        task: {
          protocolVersion: "2026-07-28",
          resultType: "task",
          taskId: "task_b07_roundtrip",
          status: "working",
          statusMessage: "Running check",
          createdAt: new Date(nowMs).toISOString(),
          lastUpdatedAt: new Date(nowMs).toISOString(),
          ttlMs: 30_000,
          pollIntervalMs: 500,
          isError: false,
        },
      });
      const fetchedTask = await botPlatform.outboundMcpClient.tasksGet({
        serverId: "desk",
        taskId: "task_b07_roundtrip",
      });
      expect(fetchedTask.taskId).toBe("task_b07_roundtrip");
      expect(fetchedTask.status).toBe("working");

      server.database.client
        .prepare(
          `INSERT INTO bot_exec_hosts (host_id, kind, label, address, state, created_at, updated_at)
           VALUES ('host_remote_offline', 'remote_agentflow', 'Remote Box', 'rn-remote-1', 'unreachable', ?, ?)`,
        )
        .run(nowMs, nowMs);
      server.database.client
        .prepare(
          "UPDATE bots SET exec_host_id = 'host_remote_offline' WHERE bot_id = 'bot_o10_prod'",
        )
        .run();
      expect(() =>
        createRunnerBotModelExecutorForBot({
          db: server.database.client,
          runners: server.runners,
          botId: "bot_o10_prod",
        }),
      ).toThrow(/not ready/i);
    } finally {
      await server.close();
      await removeTree(homeDir);
    }
  });

  it("enforces live estop_epoch monotonicity, differentiates side_effect steps, reconciles pending bot_mcp_tasks, and recovers stale .reclaim locks on backup restore (O6, B14, M18)", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "af-o6-b14-"));
    try {
      const backupSrc = join(workDir, "backup-src");
      const liveHome = join(workDir, "live-home");
      const restoreTarget = join(workDir, "restore-target");
      const bundleDir = join(workDir, "bundle");
      mkdirSync(backupSrc, { recursive: true });
      mkdirSync(liveHome, { recursive: true });
      mkdirSync(restoreTarget, { recursive: true });
      mkdirSync(bundleDir, { recursive: true });

      const nowMs = Date.UTC(2026, 10, 25, 12, 0, 0);
      const srcOpen = openDatabase(join(backupSrc, "codeden.db"));
      try {
        const store = new BotStore(srcOpen.client, { skipSchemaInit: true, now: () => nowMs });
        store.createBot({
          botId: "bot_o6",
          slug: "o6-bot",
          displayName: "O6 Bot",
          kind: "specialist",
          role: "ops",
          soulSha256: "a".repeat(64),
          autonomyLevel: 1,
          execTier: 1,
        });
        srcOpen.client
          .prepare(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, token_budget, state, created_at, updated_at) VALUES ('run_o6', 'bot_o6', 'custom', 'ch_o6', 'owner', 0, 1, 1, 10000, 'RUNNING', ?, ?)",
          )
          .run(nowMs, nowMs);
        srcOpen.client
          .prepare(
            `INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, idempotency_key, state, input_sha256)
             VALUES
               ('step_side_fx', 'run_o6', 1, 'tool', 'write_external', 1, 'idem_fx', 'executing', ?),
               ('step_read_only', 'run_o6', 2, 'llm_turn', 'read_local', 0, 'idem_ro', 'executing', ?)`,
          )
          .run("b".repeat(64), "c".repeat(64));
        srcOpen.client
          .prepare(
            `INSERT INTO bot_mcp_tasks (
              server_id, task_id, bot_id, run_id, step_id, tool_name, route_mode, shim_id,
              protocol_version, status, effective_poll_interval_ms, next_poll_at,
              send_intent_state, created_at, updated_at, terminal_at
            ) VALUES ('srv-1', 'task_o6', 'bot_o6', 'run_o6', 'step_side_fx', 'mail.send', 'native', NULL, '2026-07-28', 'input_required', 250, ?, 'sent', ?, ?, NULL)`,
          )
          .run(nowMs, nowMs, nowMs);
        srcOpen.client
          .prepare(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '2', ?)",
          )
          .run(nowMs);
      } finally {
        srcOpen.close();
      }

      const liveOpen = openDatabase(join(liveHome, "codeden.db"));
      try {
        liveOpen.client
          .prepare(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
          )
          .run(nowMs);
        liveOpen.client
          .prepare(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '4', ?)",
          )
          .run(nowMs);
      } finally {
        liveOpen.close();
      }

      const bundlePath = join(bundleDir, "o6-b14.afbk");
      await createEncryptedBackup({
        sourceDir: backupSrc,
        outputFilePath: bundlePath,
        passphrase: "o6-b14-strong-passphrase",
      });

      const staleReclaimDir = join(liveHome, `${DESK_SERVER_LOCK_FILENAME}.reclaim`);
      mkdirSync(staleReclaimDir, { recursive: true });
      writeFileSync(join(liveHome, DESK_SERVER_LOCK_FILENAME), "999999\n");

      const restored = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreTarget,
        passphrase: "o6-b14-strong-passphrase",
        liveHomeDir: liveHome,
      });
      expect(restored.sqliteSanitization?.sanitizedDeskDb).toBe(true);
      expect(restored.sqliteSanitization?.uncertainRunSteps).toBe(1);

      const verifyDb = new DatabaseSync(join(restoreTarget, "codeden.db"), { readOnly: true });
      try {
        const estopFlag = verifyDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { readonly value?: string } | undefined;
        const estopEpochFlag = verifyDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
          .get() as { readonly value?: string } | undefined;
        expect(estopFlag?.value).toBe("1");
        expect(estopEpochFlag?.value).toBe("5");

        const fxStep = verifyDb
          .prepare("SELECT state FROM bot_run_steps WHERE step_id = 'step_side_fx'")
          .get() as { readonly state: string };
        const roStep = verifyDb
          .prepare("SELECT state FROM bot_run_steps WHERE step_id = 'step_read_only'")
          .get() as { readonly state: string };
        expect(fxStep.state).toBe("uncertain");
        expect(roStep.state).toBe("failed");

        const mcpTask = verifyDb
          .prepare("SELECT send_intent_state FROM bot_mcp_tasks WHERE task_id = 'task_o6'")
          .get() as { readonly send_intent_state: string };
        expect(mcpTask.send_intent_state).toBe("reconcile_required");
      } finally {
        verifyDb.close();
      }
    } finally {
      await removeTree(workDir);
    }
  });
});
