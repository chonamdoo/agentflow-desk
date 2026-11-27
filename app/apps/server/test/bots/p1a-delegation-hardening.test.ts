import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  AfDelegationManager,
  type AfScopedWorkerProvider,
  AfSubmitError,
  computeApprovalPayloadSha256,
  computeDelegationRequestId,
  DEFAULT_AF_DELEGATION_COMPOSITION,
  SqliteAfDelegationStore,
} from "../../src/bots/af-delegation/af-delegation";
import {
  checkManagedDelegationCapability,
  MIN_MANAGED_LANDLOCK_ABI,
  parseLandlockAbiFromDoctorJson,
  probeDelegationHostCapabilities,
  resolveDelegationHostCapabilities,
} from "../../src/bots/af-delegation/delegation-capabilities";
import { SqliteEstopStore } from "../../src/bots/box/harness-gate";
import { InputArbiter } from "../../src/bots/computer/input-arbiter";
import { TakeoverController } from "../../src/bots/computer/takeover-fsm";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
} from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  type AfCommandBridge,
  type AfCommandBridgeCall,
  createBotPlatformWiring,
  createRealAfControlBridgeAdapter,
  recoverBotPlatformOnBoot,
} from "../../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import { sha256Hex } from "../../src/bots/receipts/receipt-validators";
import { executeBotRunLive } from "../../src/bots/runtime/bot-live-run";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import { openDatabase } from "../../src/db/client";
import type { RunnerRouter } from "../../src/services/runner-port";

function createStubRunners(): RunnerRouter {
  return {
    home: () => ({
      providers: () => [],
    }),
  } as unknown as RunnerRouter;
}

function createCodingBot(
  db: ReturnType<typeof openDatabase>["client"],
  opts: {
    readonly botId: string;
    readonly slug: string;
    readonly autonomyLevel: 0 | 1 | 2 | 3;
  },
) {
  const store = new BotStore(db);
  return store.createBot({
    botId: opts.botId,
    slug: opts.slug,
    displayName: opts.slug,
    kind: "specialist",
    role: "coding_coordinator",
    soulSha256: sha256Hex(`soul:${opts.botId}`),
    autonomyLevel: opts.autonomyLevel,
    execTier: 1,
  }).bot;
}

function createFakeAfInvoker(opts: {
  readonly repoId: string;
  readonly onStart?: (call: AfCommandBridgeCall) => {
    readonly code: number | null;
    readonly stdout: string;
    readonly stderr: string;
    readonly timedOut?: boolean;
  };
  readonly isDone?: () => boolean;
  readonly baseCommit?: string;
  readonly headCommit?: string;
  readonly calls?: AfCommandBridgeCall[];
}): AfCommandBridge {
  const baseCommit = opts.baseCommit ?? "1".repeat(40);
  const headCommit = opts.headCommit ?? "2".repeat(40);
  const verifyPayload = [{ step: "test", exitCode: 0, passed: true }];
  const rawRunDoneLine = `{"schema":1,"name":"run.done","time":"2026-11-26T00:00:00Z","attributes":{"commit":"${headCommit}"}}`;
  let seq = 0;

  return async (call) => {
    opts.calls?.push(call);
    if (call.argv[0] === "start") {
      if (opts.onStart) return opts.onStart(call);
      seq += 1;
      const runId = `af-run-${seq}`;
      return {
        code: 0,
        stdout: `${JSON.stringify({ run: runId })}\n`,
        stderr: "",
      };
    }
    const runIdx = call.argv.indexOf("--run");
    const afRunId = runIdx >= 0 ? (call.argv[runIdx + 1] ?? "") : "";
    if (call.argv.includes("--board")) {
      return {
        code: 0,
        stdout: JSON.stringify({
          project: { id: opts.repoId },
          runs: [{ run: afRunId, desired: opts.isDone?.() ? "done" : "running" }],
        }),
        stderr: "",
      };
    }
    if (call.argv.includes("--summary")) {
      return {
        code: 0,
        stdout: JSON.stringify({
          summary: {
            schema: 1,
            run: afRunId,
            sha: headCommit,
            base_oid: baseCommit,
            verify: verifyPayload,
            changed_paths: { n: 1, paths: ["src/fix.ts"] },
          },
        }),
        stderr: "",
      };
    }
    if (call.argv.includes("--watch") && call.argv.includes("--events")) {
      return {
        code: 0,
        stdout: `${rawRunDoneLine}\n`,
        stderr: "",
      };
    }
    return { code: 1, stdout: "", stderr: "unexpected command" };
  };
}

describe("Phase 1a delegation hardening + D3-B / D4-Phase-1 bridge", () => {
  it("1a-1: binds bot_approvals af_delegate consumption strictly to runId and stepId (rejects cross-run & cross-step replay)", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-1a1-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-1a1",
        slug: "coder-1a1",
        autonomyLevel: 0,
      });
      const calls: AfCommandBridgeCall[] = [];
      const wiring = createBotPlatformWiring({
        db,
        homeDir,
        runners: createStubRunners(),
        afInvoker: createFakeAfInvoker({ repoId: "repo-1a1", calls }),
        resolveRepoPath: () => homeDir,
      });
      const manager = wiring.delegationManager;
      expect(manager).not.toBeNull();
      if (!manager) return;

      const task = "Fix auth boundary";
      const acceptance = "pnpm test passes";
      const taskSha = computeApprovalPayloadSha256({
        repoId: "repo-1a1",
        task,
        acceptance,
      });
      const nowMs = Date.now();
      createApprovalRequestRecord(
        db,
        {
          approvalId: "apr-run-a",
          botId: bot.botId,
          runId: "run-A",
          actionId: "step-A",
          actionClass: "af_delegate",
          reversible: false,
          tainted: false,
          payloadSha256: taskSha,
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(db, "apr-run-a", {
        approvedBy: "owner-1",
        channel: "desktop",
        nowMs,
      });

      const crossRunAttempt = await manager.delegate({
        botId: bot.botId,
        runId: "run-B",
        stepId: "step-A",
        repoId: "repo-1a1",
        allowedRepoIds: ["repo-1a1"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-run-a",
      });
      expect(crossRunAttempt).toMatchObject({
        outcome: "ask",
        reason: "autonomy_requires_approval",
      });
      expect(calls).toHaveLength(0);

      const crossStepAttempt = await manager.delegate({
        botId: bot.botId,
        runId: "run-A",
        stepId: "step-B",
        repoId: "repo-1a1",
        allowedRepoIds: ["repo-1a1"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-run-a",
      });
      expect(crossStepAttempt).toMatchObject({
        outcome: "ask",
        reason: "autonomy_requires_approval",
      });
      expect(calls).toHaveLength(0);

      createApprovalRequestRecord(
        db,
        {
          approvalId: "apr-wrong-class",
          botId: bot.botId,
          runId: "run-A",
          actionId: "step-A",
          actionClass: "send",
          reversible: false,
          tainted: false,
          payloadSha256: taskSha,
          ttlSec: 300,
        },
        nowMs,
      );
      approveRequestRecord(db, "apr-wrong-class", {
        approvedBy: "owner-1",
        channel: "desktop",
        nowMs,
      });
      const wrongClassAttempt = await manager.delegate({
        botId: bot.botId,
        runId: "run-A",
        stepId: "step-A",
        repoId: "repo-1a1",
        allowedRepoIds: ["repo-1a1"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-wrong-class",
      });
      expect(wrongClassAttempt.outcome).toBe("ask");
      expect(calls).toHaveLength(0);

      const statusBeforeBound = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get("apr-run-a") as { status: string };
      expect(statusBeforeBound.status).toBe("approved");

      const matchingAttempt = await manager.delegate({
        botId: bot.botId,
        runId: "run-A",
        stepId: "step-A",
        repoId: "repo-1a1",
        allowedRepoIds: ["repo-1a1"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-run-a",
      });
      expect(matchingAttempt.outcome).toBe("submitted");
      expect(calls).toHaveLength(1);

      const statusAfterBound = db
        .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
        .get("apr-run-a") as { status: string };
      expect(statusAfterBound.status).toBe("consumed");

      const seenVerifierInputs: Array<{ runId: string; stepId: string }> = [];
      const guardProbeManager = new AfDelegationManager({
        controlBridge: {
          submitRun: async () => ({ afRunId: "af-guard-probe" }),
          readRunStatus: async (afRunId) => ({
            afRunId,
            repoId: "repo-1a1",
            fresh: true,
            state: "running",
          }),
        },
        tamperGate: {
          evaluate: async (input) => ({
            passed: true,
            baseCommit: "1".repeat(40),
            headCommit: input.headCommit,
            ruleVersion: "v1",
            resultSha256: sha256Hex("tamper"),
          }),
        },
        verifyOwnerApproval: (input) => {
          seenVerifierInputs.push({ runId: input.runId, stepId: input.stepId });
          return input.runId === "run-expected" && input.stepId === "step-expected";
        },
      });
      const unguardedCrossRun = await guardProbeManager.delegate({
        botId: bot.botId,
        runId: "run-other",
        stepId: "step-expected",
        repoId: "repo-1a1",
        allowedRepoIds: ["repo-1a1"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-probe",
      });
      expect(unguardedCrossRun.outcome).toBe("ask");
      expect(seenVerifierInputs).toEqual([{ runId: "run-other", stepId: "step-expected" }]);
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it("1a-2: separates deterministic af start refusal (FAILED) from timeout/uncertain (uncertain + NEEDS_YOU), reconciles PENDING af_run_id=null, and classifies channel:telegram provenance", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-1a2-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-1a2",
        slug: "coder-1a2",
        autonomyLevel: 3,
      });
      let mode: "refusal" | "timeout" | "ok" = "refusal";
      const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
        invoker: createFakeAfInvoker({
          repoId: "repo-1a2",
          onStart: () => {
            if (mode === "refusal") {
              return {
                code: 2,
                stdout: "",
                stderr: "af: composition_required: no composition configured",
              };
            }
            if (mode === "timeout") {
              return {
                code: null,
                stdout: "",
                stderr: "command timed out after 30000ms",
                timedOut: true,
              };
            }
            return { code: 0, stdout: JSON.stringify({ run: "af-ok-1" }), stderr: "" };
          },
        }),
        resolveRepoPath: () => homeDir,
      });
      const store = new SqliteAfDelegationStore(db);
      const manager = new AfDelegationManager({
        controlBridge,
        tamperGate,
        store,
        persistedEstop: new SqliteEstopStore(db),
      });

      const refusalTaskSha = computeApprovalPayloadSha256({
        repoId: "repo-1a2",
        task: "Deterministic refusal task",
        acceptance: "Tests pass",
      });
      manager.registerOwnerApproval({
        approvalId: "apr-refusal",
        botId: bot.botId,
        repoId: "repo-1a2",
        taskSha256: refusalTaskSha,
      });
      const refusalRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Deterministic refusal task",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-1a2",
          allowedRepoIds: ["repo-1a2"],
          task: "Deterministic refusal task",
          acceptance: "Tests pass",
          runId: "run-refusal",
          stepId: "step-refusal",
          ownerApprovalId: "apr-refusal",
        },
      });
      expect(refusalRes.ok).toBe(false);
      if (!refusalRes.ok) {
        expect(refusalRes.code).toBe("af_start_composition_required");
      }
      const refusalRun = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get("run-refusal") as { state: string };
      const refusalStep = db
        .prepare("SELECT state FROM bot_run_steps WHERE step_id = ?")
        .get("step-refusal") as { state: string };
      const refusalDel = db
        .prepare("SELECT status, af_run_id FROM af_delegations WHERE run_id = ? AND step_id = ?")
        .get("run-refusal", "step-refusal") as { status: string; af_run_id: string | null };
      expect(refusalRun.state).toBe("FAILED");
      expect(refusalStep.state).toBe("failed");
      expect(refusalDel.status).toBe("FAILED");

      const { controlBridge: invalidCompBridge, tamperGate: invalidCompTamper } =
        createRealAfControlBridgeAdapter({
          invoker: createFakeAfInvoker({
            repoId: "repo-1a2",
            onStart: () => ({
              code: 2,
              stdout: '{"refused":"composition_invalid","message":"V07"}\n',
              stderr: "af: composition_invalid: V07 forward cycle\n",
            }),
          }),
          resolveRepoPath: () => homeDir,
        });
      const invalidCompManager = new AfDelegationManager({
        controlBridge: invalidCompBridge,
        tamperGate: invalidCompTamper,
        store,
        persistedEstop: new SqliteEstopStore(db),
      });
      const invalidCompTaskSha = computeApprovalPayloadSha256({
        repoId: "repo-1a2",
        task: "Invalid custom YAML delegation task",
        acceptance: "Tests pass",
      });
      invalidCompManager.registerOwnerApproval({
        approvalId: "apr-invalid-comp",
        botId: bot.botId,
        repoId: "repo-1a2",
        taskSha256: invalidCompTaskSha,
      });
      const invalidCompRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Invalid custom YAML delegation task",
        actorId: "owner-1",
        codingDelegation: {
          manager: invalidCompManager,
          repoId: "repo-1a2",
          allowedRepoIds: ["repo-1a2"],
          composition: ".agent-flow/compositions/bad.yaml",
          task: "Invalid custom YAML delegation task",
          acceptance: "Tests pass",
          runId: "run-invalid-comp",
          stepId: "step-invalid-comp",
          ownerApprovalId: "apr-invalid-comp",
        },
      });
      expect(invalidCompRes.ok).toBe(false);
      if (!invalidCompRes.ok) {
        expect(invalidCompRes.code).toBe("af_start_composition_invalid");
      }
      const invalidCompDel = db
        .prepare("SELECT status FROM af_delegations WHERE run_id = ? AND step_id = ?")
        .get("run-invalid-comp", "step-invalid-comp") as { status: string };
      expect(invalidCompDel.status).toBe("FAILED");
      expect(refusalDel.af_run_id).toBeNull();

      mode = "timeout";
      const timeoutTaskSha = computeApprovalPayloadSha256({
        repoId: "repo-1a2",
        task: "Timeout uncertain task",
        acceptance: "Tests pass",
      });
      manager.registerOwnerApproval({
        approvalId: "apr-timeout",
        botId: bot.botId,
        repoId: "repo-1a2",
        taskSha256: timeoutTaskSha,
      });
      const timeoutRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Timeout uncertain task",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-1a2",
          allowedRepoIds: ["repo-1a2"],
          task: "Timeout uncertain task",
          acceptance: "Tests pass",
          runId: "run-timeout",
          stepId: "step-timeout",
          ownerApprovalId: "apr-timeout",
        },
      });
      expect(timeoutRes.ok).toBe(false);
      if (!timeoutRes.ok) {
        expect(timeoutRes.code).toBe("af_start_timeout");
      }
      const timeoutRun = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get("run-timeout") as { state: string };
      const timeoutStep = db
        .prepare("SELECT state FROM bot_run_steps WHERE step_id = ?")
        .get("step-timeout") as { state: string };
      expect(timeoutRun.state).toBe("NEEDS_YOU");
      expect(timeoutStep.state).toBe("uncertain");

      const runtime = new BotRunRuntime(db, {
        vault: { get: () => null },
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-orphan-pending",
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-orphan",
        rootPrincipal: "owner-1",
      });
      runtime.transitionRun("run-orphan-pending", "RUNNING");
      runtime.planStep({
        stepId: "step-orphan-pending",
        runId: "run-orphan-pending",
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex("orphan"),
      });
      runtime.startStep("step-orphan-pending");
      runtime.transitionRun("run-orphan-pending", "WAITING_DELEGATION");
      store.saveRecord({
        delegationId: "afdel_orphan_99",
        requestId: computeDelegationRequestId("run-orphan-pending", "step-orphan-pending"),
        botId: bot.botId,
        runId: "run-orphan-pending",
        stepId: "step-orphan-pending",
        repoId: "repo-1a2",
        taskSha256: sha256Hex("orphan"),
        repeatFailedTaskKey: sha256Hex("orphan-repeat"),
        taint: 0,
        afRunId: null,
        status: "PENDING",
        observedAt: null,
        runDoneEventSha256: null,
        tamperVerdictSha256: null,
        receipt: null,
      });

      const driver = new P45RunDriver({
        db,
        delegationManager: manager,
      });
      await driver.drainOnce();

      const orphanRun = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get("run-orphan-pending") as { state: string };
      const orphanStep = db
        .prepare("SELECT state FROM bot_run_steps WHERE step_id = ?")
        .get("step-orphan-pending") as { state: string };
      const orphanDel = db
        .prepare("SELECT status FROM af_delegations WHERE delegation_id = ?")
        .get("afdel_orphan_99") as { status: string };
      expect(orphanRun.state).toBe("NEEDS_YOU");
      expect(orphanStep.state).toBe("uncertain");
      expect(orphanDel.status).toBe("NEEDS_YOU");

      const channelAsk = await manager.delegate({
        botId: bot.botId,
        runId: "run-channel-prov",
        stepId: "step-channel-prov",
        repoId: "repo-1a2",
        allowedRepoIds: ["repo-1a2"],
        task: "Fix from telegram",
        acceptance: "Tests pass",
        taint: 0,
        autonomyLevel: 3,
        provenance: "channel:telegram",
      });
      expect(channelAsk).toMatchObject({
        outcome: "ask",
        reason: "automation_requires_approval",
      });

      const ownerAsk = await manager.delegate({
        botId: bot.botId,
        runId: "run-owner-prov",
        stepId: "step-owner-prov",
        repoId: "repo-1a2",
        allowedRepoIds: ["repo-1a2"],
        task: "Fix from owner",
        acceptance: "Tests pass",
        taint: 0,
        autonomyLevel: 3,
        provenance: "owner",
      });
      expect(ownerAsk).toMatchObject({
        outcome: "ask",
        reason: "autonomy_requires_approval",
      });
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it("1a-3: preserves WAITING_DELEGATION with non-null af_run_id across crash recovery without calling af abort, while still escalating unsubmitted af_delegate steps", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-1a3-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-1a3",
        slug: "coder-1a3",
        autonomyLevel: 0,
      });
      let remoteDone = false;
      const calls: AfCommandBridgeCall[] = [];
      const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
        invoker: createFakeAfInvoker({
          repoId: "repo-1a3",
          isDone: () => remoteDone,
          calls,
        }),
        resolveRepoPath: () => homeDir,
        readGitDiff: () => "diff --git a/src/fix.ts b/src/fix.ts\n+export const ok = true;\n",
      });
      const store = new SqliteAfDelegationStore(db);
      const manager = new AfDelegationManager({
        controlBridge,
        tamperGate,
        store,
        persistedEstop: new SqliteEstopStore(db),
      });

      const taskSha = computeApprovalPayloadSha256({
        repoId: "repo-1a3",
        task: "Long-running coding task",
        acceptance: "Tests pass",
      });
      manager.registerOwnerApproval({
        approvalId: "apr-1a3",
        botId: bot.botId,
        repoId: "repo-1a3",
        taskSha256: taskSha,
      });
      const waitingRes = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Long-running coding task",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-1a3",
          allowedRepoIds: ["repo-1a3"],
          task: "Long-running coding task",
          acceptance: "Tests pass",
          runId: "run-crash-active",
          stepId: "step-crash-active",
          ownerApprovalId: "apr-1a3",
        },
      });
      expect(waitingRes.ok).toBe(true);
      if (waitingRes.ok) {
        expect(waitingRes.run.state).toBe("WAITING_DELEGATION");
      }

      const runtime = new BotRunRuntime(db, {
        vault: { get: () => null },
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-crash-unsubmitted",
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-unsub",
        rootPrincipal: "owner-1",
      });
      runtime.transitionRun("run-crash-unsubmitted", "RUNNING");
      runtime.planStep({
        stepId: "step-crash-unsubmitted",
        runId: "run-crash-unsubmitted",
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex("unsubmitted"),
      });
      runtime.startStep("step-crash-unsubmitted");
      runtime.transitionRun("run-crash-unsubmitted", "WAITING_DELEGATION");
      store.saveRecord({
        delegationId: "afdel_unsub_1",
        requestId: computeDelegationRequestId("run-crash-unsubmitted", "step-crash-unsubmitted"),
        botId: bot.botId,
        runId: "run-crash-unsubmitted",
        stepId: "step-crash-unsubmitted",
        repoId: "repo-1a3",
        taskSha256: sha256Hex("unsubmitted"),
        repeatFailedTaskKey: sha256Hex("unsubmitted-repeat"),
        taint: 0,
        afRunId: null,
        status: "PENDING",
        observedAt: null,
        runDoneEventSha256: null,
        tamperVerdictSha256: null,
        receipt: null,
      });

      const bootReport = recoverBotPlatformOnBoot({
        db,
        arbiter: new InputArbiter({ initialOwner: "bot" }),
        takeover: new TakeoverController({ arbiter: new InputArbiter() }),
      });
      expect(bootReport.estopActive).toBe(false);
      expect(runtime.getRun("run-crash-active")?.state).toBe("WAITING_DELEGATION");
      expect(runtime.getStep("step-crash-active")?.state).toBe("executing");
      expect(runtime.getRun("run-crash-unsubmitted")?.state).toBe("NEEDS_YOU");
      expect(runtime.getStep("step-crash-unsubmitted")?.state).toBe("uncertain");
      expect(calls.some((c) => c.argv[0] === "abort")).toBe(false);

      remoteDone = true;
      const restartedManager = new AfDelegationManager({
        controlBridge,
        tamperGate,
        store: new SqliteAfDelegationStore(db),
        persistedEstop: new SqliteEstopStore(db),
      });
      const driver = new P45RunDriver({
        db,
        delegationManager: restartedManager,
      });
      await driver.drainOnce();

      expect(runtime.getRun("run-crash-active")?.state).toBe("DONE");
      expect(calls.some((c) => c.argv[0] === "abort")).toBe(false);
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it("1a-4: pauses L0 delegation in WAITING_APPROVAL and resumes with a single af_delegate approval without requiring resume_run (while keeping NEEDS_YOU for tainted recovery)", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-1a4-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-1a4",
        slug: "coder-1a4",
        autonomyLevel: 0,
      });
      let remoteDone = true;
      const calls: AfCommandBridgeCall[] = [];
      const wiring = createBotPlatformWiring({
        db,
        homeDir,
        runners: createStubRunners(),
        afInvoker: createFakeAfInvoker({
          repoId: "repo-1a4",
          isDone: () => remoteDone,
          calls,
        }),
        resolveRepoPath: () => homeDir,
      });
      const manager = wiring.delegationManager;
      expect(manager).not.toBeNull();
      if (!manager) return;

      remoteDone = false;
      const paused = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Refactor parser",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-1a4",
          allowedRepoIds: ["repo-1a4"],
          task: "Refactor parser",
          acceptance: "All unit tests pass",
        },
      });
      expect(paused.ok).toBe(true);
      if (!paused.ok) return;
      expect(paused.run.state).toBe("WAITING_APPROVAL");
      expect(calls).toHaveLength(0);

      const approvalRow = db
        .prepare(
          "SELECT approval_id, action_id, action_class, status FROM bot_approvals WHERE run_id = ?",
        )
        .get(paused.run.runId) as {
        approval_id: string;
        action_id: string;
        action_class: string;
        status: string;
      };
      expect(approvalRow.action_class).toBe("af_delegate");
      expect(approvalRow.status).toBe("pending");

      approveRequestRecord(db, approvalRow.approval_id, {
        approvedBy: "owner-1",
        channel: "desktop",
        nowMs: Date.now(),
      });

      const resumed = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Refactor parser",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-1a4",
          allowedRepoIds: ["repo-1a4"],
          task: "Refactor parser",
          acceptance: "All unit tests pass",
          runId: paused.run.runId,
          stepId: approvalRow.action_id,
          ownerApprovalId: approvalRow.approval_id,
        },
      });
      expect(resumed.ok).toBe(true);
      if (!resumed.ok) return;
      expect(resumed.run.state).toBe("WAITING_DELEGATION");
      expect(calls.filter((c) => c.argv[0] === "start")).toHaveLength(1);

      const totalApprovalsForRun = db
        .prepare("SELECT COUNT(*) AS n FROM bot_approvals WHERE run_id = ?")
        .get(paused.run.runId) as { n: number };
      expect(totalApprovalsForRun.n).toBe(1);

      const taintedPaused = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Untrusted webhook patch",
        actorId: "webhook",
        codingDelegation: {
          manager,
          repoId: "repo-1a4",
          allowedRepoIds: ["repo-1a4"],
          task: "Apply external patch",
          acceptance: "Tests pass",
          taint: 1,
        },
      });
      expect(taintedPaused.ok).toBe(true);
      if (!taintedPaused.ok) return;
      expect(taintedPaused.run.state).toBe("NEEDS_YOU");

      await expect(
        executeBotRunLive({
          db,
          botId: bot.botId,
          prompt: "Untrusted webhook patch",
          actorId: "owner-1",
          codingDelegation: {
            manager,
            repoId: "repo-1a4",
            allowedRepoIds: ["repo-1a4"],
            task: "Apply external patch",
            acceptance: "Tests pass",
            runId: taintedPaused.run.runId,
            taint: 1,
          },
        }),
      ).rejects.toThrow(/Explicit approvalId is required to resume from NEEDS_YOU/);
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it("D3-B/D4-Phase-1: enforces C-2 scoped providers, defaults --composition to core-stage1@1, validates --model/--effort/--managed argv rules, and preserves 3-tuple approval hash", async () => {
    const startArgvs: string[][] = [];
    const { controlBridge } = createRealAfControlBridgeAdapter({
      invoker: async (call) => {
        startArgvs.push([...call.argv]);
        return {
          code: 0,
          stdout: JSON.stringify({ run: `af-run-${startArgvs.length}` }),
          stderr: "",
        };
      },
      resolveRepoPath: () => "/tmp/repo-d3b",
    });

    const baseHash = computeApprovalPayloadSha256({
      repoId: "repo-d3b",
      task: "Implement D3-B",
      acceptance: "All checks pass",
    });

    const defaultSubmit = await controlBridge.submitRun({
      requestId: computeDelegationRequestId("run-def", "step-def"),
      stepId: "step-def",
      repoId: "repo-d3b",
      task: "Implement D3-B",
      acceptance: "All checks pass",
      taskSha256: baseHash,
    });
    expect(defaultSubmit.afRunId).toBe("af-run-1");
    expect(startArgvs[0]?.slice(0, 3)).toEqual([
      "start",
      "--composition",
      DEFAULT_AF_DELEGATION_COMPOSITION,
    ]);
    expect(startArgvs[0]).not.toContain("--managed");
    expect(startArgvs[0]).not.toContain("--model");
    expect(startArgvs[0]).not.toContain("--effort");

    const managedSubmit = await controlBridge.submitRun({
      requestId: computeDelegationRequestId("run-mgd", "step-mgd"),
      stepId: "step-mgd",
      repoId: "repo-d3b",
      task: "Implement D3-B",
      acceptance: "All checks pass",
      taskSha256: baseHash,
      composition: "orchestrate@1",
      workerProvider: "codex",
      workerModel: "gpt-5.4",
      workerEffort: "high",
      managed: true,
    });
    expect(managedSubmit.afRunId).toBe("af-run-2");
    expect(startArgvs[1]).toEqual([
      "start",
      "--composition",
      "orchestrate@1",
      "--provider",
      "codex",
      "--model",
      "worker=gpt-5.4",
      "--effort",
      "worker=high",
      "--managed",
      "--request-id",
      computeDelegationRequestId("run-mgd", "step-mgd"),
      "--origin",
      "bot:step-mgd",
      "Task: Implement D3-B\nAcceptance: All checks pass",
    ]);

    expect(
      computeApprovalPayloadSha256({
        repoId: "repo-d3b",
        task: "Implement D3-B",
        acceptance: "All checks pass",
      }),
    ).toBe(baseHash);

    const callsBeforeInvalid = startArgvs.length;

    for (const forbiddenProvider of [
      "agy",
      "cursor",
      "grok",
      "opencode",
      "generic-acp",
      "gemini",
    ]) {
      await expect(
        controlBridge.submitRun({
          requestId: computeDelegationRequestId("run-c2", `step-${forbiddenProvider}`),
          stepId: `step-${forbiddenProvider}`,
          repoId: "repo-d3b",
          task: "Implement D3-B",
          acceptance: "All checks pass",
          taskSha256: baseHash,
          workerProvider: forbiddenProvider as AfScopedWorkerProvider,
        }),
      ).rejects.toMatchObject({
        name: "AfSubmitError",
        kind: "deterministic_refusal",
        reasonCode: "provider_not_af_scoped",
      });
    }

    await expect(
      controlBridge.submitRun({
        requestId: computeDelegationRequestId("run-eff", "step-eff"),
        stepId: "step-eff",
        repoId: "repo-d3b",
        task: "Implement D3-B",
        acceptance: "All checks pass",
        taskSha256: baseHash,
        workerEffort: "high",
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof AfSubmitError &&
        err.kind === "deterministic_refusal" &&
        err.reasonCode === "effort_requires_model",
    );

    await expect(
      controlBridge.submitRun({
        requestId: computeDelegationRequestId("run-orch", "step-orch"),
        stepId: "step-orch",
        repoId: "repo-d3b",
        task: "Implement D3-B",
        acceptance: "All checks pass",
        taskSha256: baseHash,
        composition: "orchestrate@1",
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof AfSubmitError &&
        err.kind === "deterministic_refusal" &&
        err.reasonCode === "managed_required",
    );

    await expect(
      controlBridge.submitRun({
        requestId: computeDelegationRequestId("run-mod", "step-mod"),
        stepId: "step-mod",
        repoId: "repo-d3b",
        task: "Implement D3-B",
        acceptance: "All checks pass",
        taskSha256: baseHash,
        workerModel: "claude-opus-4-6",
      }),
    ).rejects.toSatisfy(
      (err: unknown) =>
        err instanceof AfSubmitError &&
        err.kind === "deterministic_refusal" &&
        err.reasonCode === "managed_required",
    );

    expect(startArgvs).toHaveLength(callsBeforeInvalid);
  });

  it("separates host managed capability (Linux Landlock ABI >= 6) from reviewer capability (Linux Landlock or macOS Seatbelt)", () => {
    const linuxAbi6 = resolveDelegationHostCapabilities({
      platform: "linux",
      landlockAbi: MIN_MANAGED_LANDLOCK_ABI,
      doctorContainment: "landlock",
    });
    expect(linuxAbi6.managed.supported).toBe(true);
    expect(linuxAbi6.managed.reasonCode).toBe("supported");
    expect(linuxAbi6.reviewer).toEqual({
      supported: true,
      mechanism: "landlock",
      reasonCode: "supported",
    });

    const linuxAbi5 = resolveDelegationHostCapabilities({
      platform: "linux",
      landlockAbi: 5,
      doctorContainment: "landlock",
    });
    expect(linuxAbi5.managed.supported).toBe(false);
    expect(linuxAbi5.managed.reasonCode).toBe("landlock_abi_too_low");
    expect(linuxAbi5.reviewer.supported).toBe(true);
    expect(linuxAbi5.reviewer.mechanism).toBe("landlock");

    const linuxNoLandlock = resolveDelegationHostCapabilities({
      platform: "linux",
      landlockAbi: null,
      doctorContainment: "none",
    });
    expect(linuxNoLandlock.managed.supported).toBe(false);
    expect(linuxNoLandlock.managed.reasonCode).toBe("landlock_unavailable");
    expect(linuxNoLandlock.reviewer.supported).toBe(false);

    const macSeatbelt = probeDelegationHostCapabilities({
      platform: "darwin",
      hasSeatbeltBinary: () => true,
    });
    expect(macSeatbelt.managed.supported).toBe(false);
    expect(macSeatbelt.managed.reasonCode).toBe("unsupported_platform");
    expect(macSeatbelt.reviewer).toEqual({
      supported: true,
      mechanism: "seatbelt",
      reasonCode: "supported",
    });

    const macNoSeatbelt = probeDelegationHostCapabilities({
      platform: "darwin",
      hasSeatbeltBinary: () => false,
    });
    expect(macNoSeatbelt.managed.supported).toBe(false);
    expect(macNoSeatbelt.reviewer.supported).toBe(false);

    expect(
      parseLandlockAbiFromDoctorJson(
        JSON.stringify({ doctor: { scope: { containment: "landlock", landlock_abi: 6 } } }),
      ),
    ).toEqual({ landlockAbi: 6, doctorContainment: "landlock" });
    expect(parseLandlockAbiFromDoctorJson("not-json")).toEqual({
      landlockAbi: null,
      doctorContainment: null,
    });

    expect(checkManagedDelegationCapability(macSeatbelt, { composition: "core-stage1@1" })).toEqual(
      {
        allowed: true,
      },
    );
    expect(
      checkManagedDelegationCapability(macSeatbelt, { composition: "orchestrate@1" }),
    ).toMatchObject({
      allowed: false,
      reasonCode: "unsupported_platform",
    });
    expect(
      checkManagedDelegationCapability(linuxAbi5, { workerModel: "gpt-5.4", managed: true }),
    ).toMatchObject({
      allowed: false,
      reasonCode: "landlock_abi_too_low",
    });
    expect(
      checkManagedDelegationCapability(linuxAbi6, {
        composition: "orchestrate@1",
        workerModel: "gpt-5.4",
        managed: true,
      }),
    ).toEqual({ allowed: true });
  });

  it("recovers crash windows during executeBotCodingDelegation (both pre-af_run_id PENDING and post-af_run_id RUNNING) without dropping active runs", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-crash-window-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-crash-win",
        slug: "coder-crash-win",
        autonomyLevel: 0,
      });

      const store = new SqliteAfDelegationStore(db);
      const task = "Patch parser crash window";
      const acceptance = "pnpm test";
      const taskSha = computeApprovalPayloadSha256({ repoId: "repo-cw", task, acceptance });

      store.saveApprovalGrant({
        approvalId: "apr-pre-runid",
        botId: bot.botId,
        runId: "run-cw-1",
        stepId: "step-cw-1",
        repoId: "repo-cw",
        taskSha256: taskSha,
      });
      expect(
        store.consumeApprovalGrant({
          approvalId: "apr-pre-runid",
          botId: bot.botId,
          runId: "run-other",
          stepId: "step-cw-1",
          repoId: "repo-cw",
          taskSha256: taskSha,
          now: Date.now(),
        }),
      ).toBe(false);

      const crashBeforeRunIdManager = new AfDelegationManager({
        store,
        controlBridge: {
          submitRun: async () => {
            throw new Error("simulated process crash before af_run_id");
          },
          readRunStatus: async (afRunId) => ({
            afRunId,
            repoId: "repo-cw",
            fresh: true,
            state: "running",
          }),
        },
        tamperGate: {
          evaluate: async ({ headCommit }) => ({
            passed: true,
            baseCommit: "1".repeat(40),
            headCommit,
            ruleVersion: "v1",
            resultSha256: sha256Hex("ok"),
          }),
        },
      });
      const runtime = new BotRunRuntime(db, {
        vault: { get: () => null },
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      runtime.createRun({
        runId: "run-cw-1",
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-cw-1",
        rootPrincipal: "owner-1",
        policyEpoch: bot.policyEpoch,
      });
      runtime.transitionRun("run-cw-1", "RUNNING", { reasonCode: "start" });
      runtime.planStep({
        stepId: "step-cw-1",
        runId: "run-cw-1",
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex("cw-1"),
      });
      await expect(
        crashBeforeRunIdManager.delegate({
          botId: bot.botId,
          runId: "run-cw-1",
          stepId: "step-cw-1",
          repoId: "repo-cw",
          allowedRepoIds: ["repo-cw"],
          task,
          acceptance,
          taint: 0,
          autonomyLevel: 0,
          ownerApprovalId: "apr-pre-runid",
        }),
      ).rejects.toThrow(/simulated process crash/);
      expect(runtime.getStep("step-cw-1")?.state).toBe("planned");
      const recPre = runtime.recoverAfterCrash("run-cw-1");
      expect(recPre.markedUncertainStepIds).toContain("step-cw-1");
      expect(runtime.requireRun("run-cw-1").state).toBe("NEEDS_YOU");
      const quarantinedDel = db
        .prepare("SELECT status, af_run_id FROM af_delegations WHERE run_id = ? AND step_id = ?")
        .get("run-cw-1", "step-cw-1") as { status: string; af_run_id: string | null };
      expect(quarantinedDel.status).toBe("FAILED");
      expect(quarantinedDel.af_run_id).toBeNull();
      const resubmitAttempt = await crashBeforeRunIdManager.delegate({
        botId: bot.botId,
        runId: "run-cw-1",
        stepId: "step-cw-1",
        repoId: "repo-cw",
        allowedRepoIds: ["repo-cw"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-pre-runid",
      });
      expect(resubmitAttempt).toEqual({ outcome: "denied", reason: "idempotency_conflict" });

      store.saveApprovalGrant({
        approvalId: "apr-null-unbound",
        botId: bot.botId,
        repoId: "repo-cw",
        taskSha256: taskSha,
      });
      expect(
        store.consumeApprovalGrant({
          approvalId: "apr-null-unbound",
          botId: bot.botId,
          runId: "run-any",
          stepId: "step-any",
          repoId: "repo-cw",
          taskSha256: taskSha,
          now: Date.now(),
          requireRunStepBinding: true,
        }),
      ).toBe(false);

      store.saveApprovalGrant({
        approvalId: "apr-post-runid",
        botId: bot.botId,
        runId: "run-cw-2",
        stepId: "step-cw-2",
        repoId: "repo-cw",
        taskSha256: taskSha,
      });
      let remoteDone = false;
      const afInvoker = createFakeAfInvoker({
        repoId: "repo-cw",
        isDone: () => remoteDone,
      });
      const { controlBridge: cwBridge, tamperGate: cwTamper } = createRealAfControlBridgeAdapter({
        invoker: afInvoker,
        resolveRepoPath: () => homeDir,
        resolveRunRepoId: () => "repo-cw",
        readGitDiff: () => "diff --git a/src/fix.ts b/src/fix.ts\n+export const ok = true;\n",
      });
      const crashAfterRunIdManager = new AfDelegationManager({
        store,
        controlBridge: cwBridge,
        tamperGate: cwTamper,
      });
      runtime.createRun({
        runId: "run-cw-2",
        botId: bot.botId,
        domain: "custom",
        chainId: "chain-cw-2",
        rootPrincipal: "owner-1",
        policyEpoch: bot.policyEpoch,
      });
      runtime.transitionRun("run-cw-2", "RUNNING", { reasonCode: "start" });
      runtime.planStep({
        stepId: "step-cw-2",
        runId: "run-cw-2",
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex("cw-2"),
      });
      const submittedBeforeCrash = await crashAfterRunIdManager.delegate({
        botId: bot.botId,
        runId: "run-cw-2",
        stepId: "step-cw-2",
        repoId: "repo-cw",
        allowedRepoIds: ["repo-cw"],
        task,
        acceptance,
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-post-runid",
      });
      expect(submittedBeforeCrash.outcome).toBe("submitted");
      expect(runtime.getStep("step-cw-2")?.state).toBe("planned");
      expect(runtime.requireRun("run-cw-2").state).toBe("RUNNING");

      const recPost = runtime.recoverAfterCrash("run-cw-2");
      expect(recPost.markedUncertainStepIds).toEqual([]);
      expect(runtime.getStep("step-cw-2")?.state).toBe("executing");
      expect(runtime.requireRun("run-cw-2").state).toBe("WAITING_DELEGATION");

      remoteDone = true;
      const restartedWiring = createBotPlatformWiring({
        db,
        homeDir,
        afInvoker,
        resolveRepoPath: () => homeDir,
        runners: createStubRunners(),
      });
      const driver = new P45RunDriver({
        db,
        botsRoot: join(homeDir, "bots"),
        skillTreeFs: restartedWiring.ports.skillTreeFs,
        grants: restartedWiring.ports.toolGrants,
        jail: restartedWiring.jail,
        workflowRunner: restartedWiring.workflowRunner,
        approvals: restartedWiring.ports.approvals,
        policy: restartedWiring.ports.policy,
        secrets: restartedWiring.ports.secrets,
        estop: restartedWiring.ports.estop,
        vault: restartedWiring.ports.vault,
        delegationManager: crashAfterRunIdManager,
      });
      await driver.drainOnce();
      expect(runtime.requireRun("run-cw-2").state).toBe("DONE");
      expect(runtime.getStep("step-cw-2")?.state).toBe("succeeded");
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });

  it("classifies exit 1, 4, 101, EPIPE, and unknown non-zero af start exits as uncertain_transport and validates workerProvider before consuming approvals", async () => {
    const uncertainCases: Array<{ code: number; stderr: string; expectedReason: string }> = [
      { code: 1, stderr: "i/o failure", expectedReason: "af_start_io_error" },
      {
        code: 4,
        stderr: '{"run":"af-accepted-pending"}',
        expectedReason: "af_start_accepted_pending_cleanup",
      },
      { code: 101, stderr: "thread 'main' panicked", expectedReason: "af_start_panic" },
      { code: 2, stderr: "write EPIPE", expectedReason: "af_start_epipe" },
      { code: 2, stderr: "af: busy: runner busy", expectedReason: "af_start_uncertain_exit" },
      {
        code: 2,
        stderr: "af: on_hold: project on hold",
        expectedReason: "af_start_uncertain_exit",
      },
      {
        code: 2,
        stderr: "af: at_capacity: concurrency limit",
        expectedReason: "af_start_uncertain_exit",
      },
      { code: 2, stderr: "unrecognized failure text", expectedReason: "af_start_uncertain_exit" },
    ];
    for (const tc of uncertainCases) {
      const { controlBridge } = createRealAfControlBridgeAdapter({
        invoker: async () => ({ code: tc.code, stdout: "", stderr: tc.stderr }),
        resolveRepoPath: () => "/tmp/repo-exit",
      });
      await expect(
        controlBridge.submitRun({
          requestId: computeDelegationRequestId("run-ex", `step-${tc.code}`),
          stepId: `step-${tc.code}`,
          repoId: "repo-exit",
          task: "Test exit",
          acceptance: "ok",
          taskSha256: sha256Hex("t"),
        }),
      ).rejects.toMatchObject({
        name: "AfSubmitError",
        kind: "uncertain_transport",
        reasonCode: tc.expectedReason,
      });
    }

    const { controlBridge: refusalBridge } = createRealAfControlBridgeAdapter({
      invoker: async () => ({
        code: 2,
        stdout: "",
        stderr: "af: composition_required: missing composition",
      }),
      resolveRepoPath: () => "/tmp/repo-exit",
    });
    await expect(
      refusalBridge.submitRun({
        requestId: computeDelegationRequestId("run-ref", "step-ref"),
        stepId: "step-ref",
        repoId: "repo-exit",
        task: "Test refusal",
        acceptance: "ok",
        taskSha256: sha256Hex("t"),
      }),
    ).rejects.toMatchObject({
      name: "AfSubmitError",
      kind: "deterministic_refusal",
      reasonCode: "af_start_composition_required",
    });

    const customArgvs: string[][] = [];
    const { controlBridge: customDelegationBridge } = createRealAfControlBridgeAdapter({
      invoker: async (call) => {
        customArgvs.push([...call.argv]);
        return {
          code: 0,
          stdout: '{"run":"run-custom-delegate"}\n',
          stderr: "",
        };
      },
      resolveRepoPath: () => "/tmp/repo-custom",
    });
    const customSubmitted = await customDelegationBridge.submitRun({
      requestId: computeDelegationRequestId("run-custom", "step-custom-ok"),
      stepId: "step-custom-ok",
      repoId: "repo-custom",
      composition: ".agent-flow/compositions/custom.yaml",
      task: "Run custom v2 YAML",
      acceptance: "ok",
      taskSha256: sha256Hex("custom"),
    });
    expect(customSubmitted.afRunId).toBe("run-custom-delegate");
    expect(customArgvs).toHaveLength(1);
    expect(customArgvs[0]).toContain(".agent-flow/compositions/custom.yaml");

    await expect(
      customDelegationBridge.submitRun({
        requestId: computeDelegationRequestId("run-custom", "step-traversal"),
        stepId: "step-traversal",
        repoId: "repo-custom",
        composition: "../outside.yaml",
        task: "Must reject traversal",
        acceptance: "ok",
        taskSha256: sha256Hex("traversal"),
      }),
    ).rejects.toMatchObject({
      name: "AfSubmitError",
      kind: "deterministic_refusal",
      reasonCode: "invalid_composition",
    });
    expect(customArgvs).toHaveLength(1);

    for (const tc of [
      {
        code: 2,
        stdout: '{"refused":"composition_invalid","message":"V07"}\n',
        stderr: "af: composition_invalid: V07 forward cycle\n",
        expectedReason: "af_start_composition_invalid",
      },
      {
        code: 78,
        stdout: "",
        stderr: "af: kit_too_old: requires afdesk/5\n",
        expectedReason: "af_start_kit_too_old",
      },
      {
        code: 78,
        stdout: "",
        stderr: "af: kit_upgrade_blocked: unfinished run exists\n",
        expectedReason: "af_start_kit_upgrade_blocked",
      },
    ]) {
      const { controlBridge: bridge } = createRealAfControlBridgeAdapter({
        invoker: async () => ({
          code: tc.code,
          stdout: tc.stdout,
          stderr: tc.stderr,
        }),
        resolveRepoPath: () => "/tmp/repo-refusal",
      });
      await expect(
        bridge.submitRun({
          requestId: computeDelegationRequestId("run-ref", `step-${tc.expectedReason}`),
          stepId: `step-${tc.expectedReason}`,
          repoId: "repo-refusal",
          composition: ".agent-flow/compositions/custom.yaml",
          task: "Test deterministic refusal",
          acceptance: "ok",
          taskSha256: sha256Hex(tc.expectedReason),
        }),
      ).rejects.toMatchObject({
        name: "AfSubmitError",
        kind: "deterministic_refusal",
        reasonCode: tc.expectedReason,
      });
    }

    const opened = openDatabase(":memory:");
    try {
      const store = new SqliteAfDelegationStore(opened.client);
      const taskSha = computeApprovalPayloadSha256({
        repoId: "repo-preval",
        task: "Invalid provider check",
        acceptance: "ok",
      });
      store.saveApprovalGrant({
        approvalId: "apr-preval",
        botId: "bot-preval",
        runId: "run-preval",
        stepId: "step-preval",
        repoId: "repo-preval",
        taskSha256: taskSha,
      });
      let submitCalled = 0;
      const manager = new AfDelegationManager({
        store,
        controlBridge: {
          submitRun: async () => {
            submitCalled += 1;
            return { afRunId: "af-should-not-run" };
          },
          readRunStatus: async (afRunId) => ({
            afRunId,
            repoId: "repo-preval",
            fresh: true,
            state: "running",
          }),
        },
        tamperGate: {
          evaluate: async ({ headCommit }) => ({
            passed: true,
            baseCommit: "1".repeat(40),
            headCommit,
            ruleVersion: "v1",
            resultSha256: sha256Hex("ok"),
          }),
        },
      });
      const denied = await manager.delegate({
        botId: "bot-preval",
        runId: "run-preval",
        stepId: "step-preval",
        repoId: "repo-preval",
        allowedRepoIds: ["repo-preval"],
        task: "Invalid provider check",
        acceptance: "ok",
        taint: 0,
        autonomyLevel: 0,
        ownerApprovalId: "apr-preval",
        workerProvider: "grok" as AfScopedWorkerProvider,
      });
      expect(denied).toEqual({ outcome: "denied", reason: "provider_not_af_scoped" });
      expect(submitCalled).toBe(0);
      expect(store.listRecords()).toHaveLength(0);
      const approvalRow = opened.client
        .prepare("SELECT consumed_at FROM af_delegation_approvals WHERE approval_id = ?")
        .get("apr-preval") as { consumed_at: number | null };
      expect(approvalRow.consumed_at).toBeNull();
    } finally {
      opened.close();
    }
  });

  it("allows verifying already-submitted delegations after project archival while keeping new submissions active-only, and preserves active runs on idempotency_conflict", async () => {
    const homeDir = mkdtempSync(join(tmpdir(), "p1a-archived-poll-"));
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const bot = createCodingBot(db, {
        botId: "bot-arch-poll",
        slug: "coder-arch-poll",
        autonomyLevel: 0,
      });
      let projectArchived = false;
      let remoteDone = false;
      const afInvoker = createFakeAfInvoker({
        repoId: "repo-arch",
        isDone: () => remoteDone,
      });
      const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
        invoker: afInvoker,
        resolveRepoPath: (repoId) => {
          if (repoId !== "repo-arch" || projectArchived) {
            throw new Error(`Unknown active registered project for repoId "${repoId}"`);
          }
          return homeDir;
        },
        resolveExistingRepoPath: (repoId) => {
          if (repoId !== "repo-arch") {
            throw new Error(`Unknown registered project for repoId "${repoId}"`);
          }
          return homeDir;
        },
        resolveRunRepoId: () => "repo-arch",
        readGitDiff: () => "diff --git a/src/a.ts b/src/a.ts\n+export const a = 1;\n",
      });
      const store = new SqliteAfDelegationStore(db);
      const manager = new AfDelegationManager({
        store,
        controlBridge,
        tamperGate,
        persistedEstop: new SqliteEstopStore(db),
      });
      const task = "Finish archived-project delegation";
      const acceptance = "tests pass";
      const taskSha = computeApprovalPayloadSha256({ repoId: "repo-arch", task, acceptance });
      store.saveApprovalGrant({
        approvalId: "apr-arch-1",
        botId: bot.botId,
        runId: "run-arch-1",
        stepId: "step-arch-1",
        repoId: "repo-arch",
        taskSha256: taskSha,
      });

      const started = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: task,
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-arch",
          allowedRepoIds: ["repo-arch"],
          task,
          acceptance,
          runId: "run-arch-1",
          stepId: "step-arch-1",
          ownerApprovalId: "apr-arch-1",
        },
      });
      expect(started.ok).toBe(true);
      if (started.ok) {
        expect(started.run.state).toBe("WAITING_DELEGATION");
      }

      const conflictingRetry = await executeBotRunLive({
        db,
        botId: bot.botId,
        prompt: "Different conflicting task",
        actorId: "owner-1",
        codingDelegation: {
          manager,
          repoId: "repo-arch",
          allowedRepoIds: ["repo-arch"],
          task: "Different conflicting task",
          acceptance,
          runId: "run-arch-1",
          stepId: "step-arch-1",
          ownerApprovalId: "apr-arch-1",
        },
      });
      expect(conflictingRetry).toMatchObject({
        ok: false,
        status: 409,
        code: "idempotency_conflict",
      });
      const runRowAfterConflict = db
        .prepare("SELECT state FROM bot_runs WHERE run_id = ?")
        .get("run-arch-1") as { state: string };
      expect(runRowAfterConflict.state).toBe("WAITING_DELEGATION");

      projectArchived = true;
      await expect(
        controlBridge.submitRun({
          requestId: computeDelegationRequestId("run-arch-2", "step-arch-2"),
          stepId: "step-arch-2",
          repoId: "repo-arch",
          task: "New submission after archive",
          acceptance: "ok",
          taskSha256: sha256Hex("new-after-archive"),
        }),
      ).rejects.toThrow(/Unknown active registered project/);

      remoteDone = true;
      const delegationRow = store.getRecordByRunStep("run-arch-1", "step-arch-1");
      expect(delegationRow).toBeDefined();
      if (!delegationRow) throw new Error("Expected delegation row");
      const verified = await manager.verifyCompletion(delegationRow.delegationId);
      expect(verified.status).toBe("DONE_VERIFIED");
    } finally {
      opened.close();
      rmSync(homeDir, { recursive: true, force: true });
    }
  });
});
