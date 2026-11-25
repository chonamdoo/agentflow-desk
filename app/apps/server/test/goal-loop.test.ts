import { describe, expect, it, vi } from "vitest";
import {
  classifyActionRisk,
  computeKpiProgressRatio,
  type GoalAfDispatcher,
  GoalLoopEngine,
  isKpiTargetMet,
  sanitizeGateFailureEvidence,
} from "../src/services/goals/goal-loop";
import {
  DEFAULT_MAX_CONSECUTIVE_FAILURES,
  GoalDefinitionSchema,
  GoalProposedActionSchema,
  MAX_FAILURE_EVIDENCE_BYTES,
} from "../src/services/goals/goal-types";

describe("P3-3 Cognition Goal/Job KPI Loop Engine (B1, B2)", () => {
  it("tracks minimize/maximize KPI targets, deduplicates cost.call v2 spend, preserves sub-microdollar precision, and enforces hard USD budget cap", async () => {
    let nowMs = Date.parse("2026-11-24T04:00:00.000Z");
    const engine = new GoalLoopEngine(
      {
        id: "goal-p99-latency",
        projectId: "proj-api",
        title: "Cut API P99 latency below 120ms",
        kpi: {
          name: "api_p99_ms",
          unit: "ms",
          direction: "minimize",
          baselineValue: 320,
          targetValue: 120,
          tolerance: 0,
        },
        budget: {
          maxCostUsd: 2.0,
          warnAtRatio: 0.75,
          maxIterations: 10,
        },
        reportIntervalMinutes: 30,
      },
      { now: () => nowMs },
    );

    expect(isKpiTargetMet(engine.definition.kpi, 220)).toBe(false);
    expect(computeKpiProgressRatio(engine.definition.kpi, 220)).toBe(0.5);

    const dispatched: string[] = [];
    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => {
        dispatched.push(action.id);
        return { accepted: true, runId: `run-${action.id}` };
      }),
    };

    const lowRiskStep = await engine.stepAction(
      {
        id: "act-bench-1",
        summary: "Run P99 benchmark probe on query path",
        riskCategory: "benchmark_probe",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.4,
        afOp: "start",
      },
      dispatcher,
    );
    expect(lowRiskStep.evaluation.decision).toBe("auto_execute");
    expect(lowRiskStep.evaluation.escalationState).toBe("NONE");
    expect(lowRiskStep.dispatched).toBe(true);
    expect(engine.getReservedCostUsd()).toBe(0.4);
    expect(dispatched).toEqual(["act-bench-1"]);

    const firstCost = engine.recordCostCall({
      callId: "call-001",
      runId: "run-act-bench-1",
      costUsd: 0.9,
      inputTokens: 12_000,
      outputTokens: 3_000,
      model: "claude-sonnet",
      recordedAt: new Date(nowMs).toISOString(),
    });
    expect(firstCost.accepted).toBe(true);
    expect(firstCost.spentCostUsd).toBe(0.9);
    expect(engine.getReservedCostUsd()).toBe(0);

    const dupCost = engine.recordCostCall({
      callId: "call-001",
      runId: "run-act-bench-1",
      costUsd: 0.9,
      recordedAt: new Date(nowMs).toISOString(),
    });
    expect(dupCost.accepted).toBe(false);
    expect(dupCost.spentCostUsd).toBe(0.9);

    const secondCost = engine.recordCostCall({
      callId: "call-002",
      runId: "run-act-bench-1",
      costUsd: 0.7,
      recordedAt: new Date(nowMs).toISOString(),
    });
    expect(secondCost.spentCostUsd).toBe(1.6);
    expect(secondCost.budgetExhausted).toBe(false);

    const reportMid = engine.buildStatusReport();
    expect(reportMid.budget.warningTriggered).toBe(true);
    expect(reportMid.budget.exhausted).toBe(false);
    expect(reportMid.markdownSummary).toContain("Cut API P99 latency below 120ms");
    expect(reportMid.markdownSummary).toContain("$1.6000 / $2.0000");

    const overBudgetStep = await engine.stepAction(
      {
        id: "act-bench-2",
        summary: "Expensive profiling sweep",
        riskCategory: "perf_profile",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.5,
      },
      dispatcher,
    );
    expect(overBudgetStep.evaluation.decision).toBe("halt_budget");
    expect(overBudgetStep.evaluation.reasonCode).toBe("budget_cap_exceeded");
    expect(overBudgetStep.evaluation.escalationState).toBe("NEEDS_YOU");
    expect(overBudgetStep.dispatched).toBe(false);
    expect(engine.getStatus()).toBe("budget_exhausted");
    expect(dispatched).toEqual(["act-bench-1"]);

    nowMs += 60_000;
    const finalReport = engine.buildStatusReport();
    expect(finalReport.status).toBe("budget_exhausted");

    const microEngine = new GoalLoopEngine({
      id: "goal-micro",
      projectId: "proj-api",
      title: "Micro cost accumulation",
      kpi: {
        name: "errs",
        unit: "count",
        direction: "minimize",
        baselineValue: 5,
        targetValue: 0,
        tolerance: 0,
      },
      budget: { maxCostUsd: 1, warnAtRatio: 0.8, maxIterations: 20 },
      reportIntervalMinutes: 60,
    });
    for (let i = 0; i < 10; i += 1) {
      microEngine.recordCostCall({
        callId: `micro-${i}`,
        costUsd: 4e-7,
        recordedAt: "2026-11-24T04:00:00.000Z",
      });
    }
    expect(microEngine.getSpentCostUsd()).toBe(0.000004);
  });

  it("blocks afOp act, classifies all sensitive/infra/absolute/unknown/dispatcher-resolved paths as high risk, binds abort-run to dispatched runs and fingerprint, and allows approved escalation once", async () => {
    expect(() =>
      GoalProposedActionSchema.parse({
        id: "act-forged-approve",
        summary: "Approve human gate automatically",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
        afOp: "act",
      }),
    ).toThrow();

    expect(() =>
      GoalProposedActionSchema.parse({
        id: "act-abort-missing-run",
        summary: "Abort without runId",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
        afOp: "abort-run",
      }),
    ).toThrow(/abort-run action requires an explicit runId/);

    expect(() =>
      GoalProposedActionSchema.parse({
        id: "act-zero-cost",
        summary: "Zero estimated cost bypass attempt",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0,
      }),
    ).toThrow();

    const sensitiveSamples: ReadonlyArray<{
      readonly path: string;
      readonly expectedCategory: "security_boundary" | "db_migration";
    }> = [
      { path: "src/AuthService.ts", expectedCategory: "security_boundary" },
      { path: "src/authentication/login.ts", expectedCategory: "security_boundary" },
      { path: "src/oauth/cb.ts", expectedCategory: "security_boundary" },
      { path: "src/crypto/keys.ts", expectedCategory: "security_boundary" },
      { path: "src/channels/pairing-store.ts", expectedCategory: "security_boundary" },
      { path: "src/vaults/x.ts", expectedCategory: "security_boundary" },
      { path: "certs/server.key", expectedCategory: "security_boundary" },
      { path: "apps/server/src/afdesk-flags.ts", expectedCategory: "security_boundary" },
      { path: ".agent-flow/ledger.jsonl", expectedCategory: "security_boundary" },
      { path: ".git/hooks/pre-commit", expectedCategory: "security_boundary" },
      { path: ".github/workflows/ci.yml", expectedCategory: "security_boundary" },
      { path: "/Users/x/.zshrc", expectedCategory: "security_boundary" },
      { path: "/etc/sudoers", expectedCategory: "security_boundary" },
      { path: "~/.ssh/id_ed25519", expectedCategory: "security_boundary" },
      { path: "package.json", expectedCategory: "security_boundary" },
      { path: "../outside/file.ts", expectedCategory: "security_boundary" },
      { path: "src/db/schema/users.ts", expectedCategory: "db_migration" },
      { path: "sql/001_init.sql", expectedCategory: "db_migration" },
      { path: "alembic/versions/1.py", expectedCategory: "db_migration" },
    ];

    for (const sample of sensitiveSamples) {
      const classified = classifyActionRisk({
        id: "act-probe",
        summary: "Minor refactor",
        riskCategory: "unit_test",
        touchesPaths: [sample.path],
        estimatedCostUsd: 0.1,
      });
      expect(classified.isHighRisk).toBe(true);
      expect(classified.effectiveCategory).toBe(sample.expectedCategory);
      expect(classified.triggeredPaths).toEqual([sample.path]);
    }

    const emptyPathsRisk = classifyActionRisk({
      id: "act-empty",
      summary: "drop users table",
      riskCategory: "refactor_local",
      touchesPaths: [],
      estimatedCostUsd: 0.1,
    });
    expect(emptyPathsRisk.isHighRisk).toBe(true);
    expect(emptyPathsRisk.unknownPaths).toBe(true);

    const engine = new GoalLoopEngine({
      id: "goal-parity",
      projectId: "proj-ts",
      title: "Raise parity pass rate to 98%",
      kpi: {
        name: "parity_pct",
        unit: "%",
        direction: "maximize",
        baselineValue: 80,
        targetValue: 98,
        tolerance: 0,
      },
      budget: {
        maxCostUsd: 10,
        warnAtRatio: 0.8,
        maxIterations: 20,
      },
      reportIntervalMinutes: 60,
    });

    const pureEval = engine.evaluateAction({
      id: "act-pure-check",
      summary: "Inspect risk without mutating engine",
      riskCategory: "db_migration",
      touchesPaths: ["apps/server/drizzle/0024_add_idx.sql"],
      estimatedCostUsd: 0.2,
    });
    expect(pureEval.decision).toBe("needs_you");
    expect(engine.getStatus()).toBe("running");
    expect(engine.buildStatusReport().pendingEscalations).toHaveLength(0);

    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => ({ accepted: true, runId: `run-${action.id}` })),
    };

    const migrationAction = {
      id: "act-db-1",
      summary: "Add index migration on sessions table",
      riskCategory: "db_migration" as const,
      touchesPaths: ["apps/server/drizzle/0024_add_idx.sql"],
      estimatedCostUsd: 0.2,
    };

    const migrationStep = await engine.stepAction(migrationAction, dispatcher);
    expect(migrationStep.evaluation.decision).toBe("needs_you");
    expect(migrationStep.evaluation.escalationState).toBe("NEEDS_YOU");
    expect(migrationStep.dispatched).toBe(false);

    const blockedWhileEscalated = await engine.stepAction(
      {
        id: "act-lint-1",
        summary: "Run lint check while escalation is open",
        riskCategory: "lint_check",
        touchesPaths: ["apps/server/src/services/goals/goal-loop.ts"],
        estimatedCostUsd: 0.05,
      },
      dispatcher,
    );
    expect(blockedWhileEscalated.evaluation.decision).toBe("needs_you");
    expect(blockedWhileEscalated.evaluation.reasonCode).toBe("pending_escalation_unresolved");
    expect(blockedWhileEscalated.dispatched).toBe(false);

    expect(engine.resolveEscalation("act-db-1", "approved")).toBe(true);
    expect(engine.getStatus()).toBe("running");

    const tamperedRetry = await engine.stepAction(
      {
        ...migrationAction,
        touchesPaths: ["apps/server/src/afdesk-flags.ts"],
      },
      dispatcher,
    );
    expect(tamperedRetry.evaluation.decision).toBe("needs_you");
    expect(tamperedRetry.dispatched).toBe(false);
    expect(engine.resolveEscalation("act-db-1", "approved")).toBe(true);

    const approvedOnce = await engine.stepAction(
      {
        ...migrationAction,
        touchesPaths: ["apps/server/src/afdesk-flags.ts"],
      },
      dispatcher,
    );
    expect(approvedOnce.evaluation.decision).toBe("auto_execute");
    expect(approvedOnce.evaluation.reasonCode).toBe("human_approved_escalation");
    expect(approvedOnce.dispatched).toBe(true);

    const secondUseEscalatesAgain = await engine.stepAction(
      {
        ...migrationAction,
        touchesPaths: ["apps/server/src/afdesk-flags.ts"],
      },
      dispatcher,
    );
    expect(secondUseEscalatesAgain.evaluation.decision).toBe("needs_you");
    expect(secondUseEscalatesAgain.dispatched).toBe(false);

    const abortEngine = new GoalLoopEngine({
      id: "goal-abort-checks",
      projectId: "proj-ts",
      title: "Restrict abort-run to owned runs",
      kpi: {
        name: "parity_pct",
        unit: "%",
        direction: "maximize",
        baselineValue: 80,
        targetValue: 98,
        tolerance: 0,
      },
      budget: { maxCostUsd: 10, warnAtRatio: 0.8, maxIterations: 10 },
      reportIntervalMinutes: 60,
    });
    const startedOwned = await abortEngine.stepAction(
      {
        id: "act-own-start",
        summary: "Start owned benchmark",
        riskCategory: "benchmark_probe",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.5,
        afOp: "start",
      },
      dispatcher,
    );
    expect(startedOwned.dispatched).toBe(true);
    expect(abortEngine.getReservedCostUsd()).toBe(0.5);

    const foreignAbort = await abortEngine.stepAction(
      {
        id: "act-foreign-abort",
        summary: "Abort unrelated run A",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
        afOp: "abort-run",
        runId: "run-foreign-A",
      },
      dispatcher,
    );
    expect(foreignAbort.evaluation.decision).toBe("needs_you");
    expect(foreignAbort.evaluation.reasonCode).toBe("foreign_run_abort");
    expect(foreignAbort.dispatched).toBe(false);

    expect(abortEngine.resolveEscalation("act-foreign-abort", "approved")).toBe(true);
    const swappedRunIdAbort = await abortEngine.stepAction(
      {
        id: "act-foreign-abort",
        summary: "Abort unrelated run A",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
        afOp: "abort-run",
        runId: "run-foreign-B",
      },
      dispatcher,
    );
    expect(swappedRunIdAbort.evaluation.decision).toBe("needs_you");
    expect(swappedRunIdAbort.evaluation.reasonCode).toBe("foreign_run_abort");
    expect(swappedRunIdAbort.dispatched).toBe(false);

    expect(abortEngine.resolveEscalation("act-foreign-abort", "approved")).toBe(true);
    const ownedAbort = await abortEngine.stepAction(
      {
        id: "act-own-abort",
        summary: "Abort own stuck benchmark",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
        afOp: "abort-run",
        runId: "run-act-own-start",
      },
      dispatcher,
    );
    expect(ownedAbort.evaluation.decision).toBe("auto_execute");
    expect(ownedAbort.dispatched).toBe(true);
    expect(abortEngine.getReservedCostUsd()).toBe(0);

    const resolvedPathEngine = new GoalLoopEngine({
      id: "goal-diff-paths",
      projectId: "proj-ts",
      title: "Use dispatcher-verified paths",
      kpi: {
        name: "parity_pct",
        unit: "%",
        direction: "maximize",
        baselineValue: 80,
        targetValue: 98,
        tolerance: 0,
      },
      budget: { maxCostUsd: 10, warnAtRatio: 0.8, maxIterations: 10 },
      reportIntervalMinutes: 60,
    });
    const pathInspectingDispatcher: GoalAfDispatcher = {
      resolveActionPaths: () => ["src/authentication/login.ts"],
      dispatch: vi.fn(async () => ({ accepted: true, runId: "run-hidden" })),
    };
    const hiddenPathAttempt = await resolvedPathEngine.stepAction(
      {
        id: "act-hidden-sec",
        summary: "Claims benign path only",
        riskCategory: "refactor_local",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      pathInspectingDispatcher,
    );
    expect(hiddenPathAttempt.evaluation.decision).toBe("needs_you");
    expect(hiddenPathAttempt.evaluation.effectiveRiskCategory).toBe("security_boundary");
    expect(hiddenPathAttempt.dispatched).toBe(false);
    expect(pathInspectingDispatcher.dispatch).not.toHaveBeenCalled();
  });

  it("prevents concurrent budget overruns via reservations, supports releasing failed run reservations, and caps total dispatches by maxIterations", async () => {
    const concurrentEngine = new GoalLoopEngine({
      id: "goal-concurrent",
      projectId: "proj-core",
      title: "No concurrent budget overrun",
      kpi: {
        name: "latency",
        unit: "ms",
        direction: "minimize",
        baselineValue: 200,
        targetValue: 100,
        tolerance: 0,
      },
      budget: { maxCostUsd: 1.0, warnAtRatio: 0.8, maxIterations: 10 },
      reportIntervalMinutes: 60,
    });

    const slowDispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => {
        await new Promise((resolve) => setTimeout(resolve, 15));
        return { accepted: true, runId: `run-${action.id}` };
      }),
    };

    const results = await Promise.all([
      concurrentEngine.stepAction(
        {
          id: "c1",
          summary: "Step 1",
          riskCategory: "unit_test",
          touchesPaths: ["apps/server/src/services/search/index.ts"],
          estimatedCostUsd: 0.6,
        },
        slowDispatcher,
      ),
      concurrentEngine.stepAction(
        {
          id: "c2",
          summary: "Step 2",
          riskCategory: "unit_test",
          touchesPaths: ["apps/server/src/services/search/index.ts"],
          estimatedCostUsd: 0.6,
        },
        slowDispatcher,
      ),
      concurrentEngine.stepAction(
        {
          id: "c3",
          summary: "Step 3",
          riskCategory: "unit_test",
          touchesPaths: ["apps/server/src/services/search/index.ts"],
          estimatedCostUsd: 0.6,
        },
        slowDispatcher,
      ),
    ]);

    expect(results.filter((r) => r.dispatched)).toHaveLength(1);
    expect(results.filter((r) => r.evaluation.decision === "halt_budget")).toHaveLength(2);
    expect(slowDispatcher.dispatch).toHaveBeenCalledTimes(1);
    expect(concurrentEngine.releaseRunReservation("run-c1")).toBe(1);
    expect(concurrentEngine.getReservedCostUsd()).toBe(0);

    const iterCapEngine = new GoalLoopEngine({
      id: "goal-iter-cap",
      projectId: "proj-core",
      title: "Cap dispatches by maxIterations",
      kpi: {
        name: "latency",
        unit: "ms",
        direction: "minimize",
        baselineValue: 200,
        targetValue: 100,
        tolerance: 0,
      },
      budget: { maxCostUsd: 100, warnAtRatio: 0.8, maxIterations: 3 },
      reportIntervalMinutes: 60,
    });
    const fastDispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => ({ accepted: true, runId: `run-${action.id}` })),
    };

    for (let i = 0; i < 3; i += 1) {
      const step = await iterCapEngine.stepAction(
        {
          id: `iter-${i}`,
          summary: `Step ${i}`,
          riskCategory: "unit_test",
          touchesPaths: ["apps/server/src/services/search/index.ts"],
          estimatedCostUsd: 0.1,
        },
        fastDispatcher,
      );
      expect(step.dispatched).toBe(true);
    }

    const fourthStep = await iterCapEngine.stepAction(
      {
        id: "iter-3",
        summary: "Step 3 exceeds maxIterations",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      fastDispatcher,
    );
    expect(fourthStep.dispatched).toBe(false);
    expect(fourthStep.evaluation.decision).toBe("halt_budget");
    expect(fourthStep.evaluation.reasonCode).toBe("max_iterations_reached");
    expect(fourthStep.evaluation.reason).toContain("Iteration count 3 reached cap 3");
    expect(fastDispatcher.dispatch).toHaveBeenCalledTimes(3);
  });

  it("requires dispatched runId and ledger run.done evidence to achieve goal and makes stop/rejection terminal (B2)", async () => {
    const engine = new GoalLoopEngine({
      id: "goal-throughput",
      projectId: "proj-core",
      title: "Reach 500 ops/sec",
      kpi: {
        name: "ops_per_sec",
        unit: "ops/s",
        direction: "maximize",
        baselineValue: 200,
        targetValue: 500,
        tolerance: 0,
      },
      budget: {
        maxCostUsd: 5,
        warnAtRatio: 0.8,
        maxIterations: 10,
      },
      reportIntervalMinutes: 60,
    });

    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async () => ({ accepted: true, runId: "run-500" })),
    };

    const dispatchedStep = await engine.stepAction(
      {
        id: "act-throughput-1",
        summary: "Optimize hot loop",
        riskCategory: "perf_profile",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.25,
      },
      dispatcher,
    );
    expect(dispatchedStep.dispatched).toBe(true);
    expect(dispatchedStep.runId).toBe("run-500");

    const selfReported = engine.recordMeasurement({
      value: 540,
      note: "Worker claimed done",
      completionEvidence: {
        runId: "run-500",
        hasRunDoneEvent: false,
        cardState: "WORKING",
      },
    });
    expect(selfReported.kpiMet).toBe(true);
    expect(selfReported.completionVerified).toBe(false);
    expect(selfReported.reasonCode).toBe("unverified_run_completion");
    expect(engine.getStatus()).toBe("running");

    const omittedEvidence = engine.recordMeasurement({
      value: 550,
      note: "No ledger evidence attached",
    });
    expect(omittedEvidence.kpiMet).toBe(true);
    expect(omittedEvidence.completionVerified).toBe(false);
    expect(omittedEvidence.reasonCode).toBe("unverified_run_completion");
    expect(engine.getStatus()).toBe("running");

    const nonDoneCardState = engine.recordMeasurement({
      value: 560,
      completionEvidence: {
        runId: "run-500",
        hasRunDoneEvent: true,
        cardState: "WORKING",
      },
    });
    expect(nonDoneCardState.completionVerified).toBe(false);
    expect(engine.getStatus()).toBe("running");

    const unrelatedRun = engine.recordMeasurement({
      value: 560,
      completionEvidence: {
        runId: "run-unrelated",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(unrelatedRun.completionVerified).toBe(false);
    expect(unrelatedRun.reasonCode).toBe("unverified_run_completion");
    expect(engine.getStatus()).toBe("running");

    const verified = engine.recordMeasurement({
      value: 540,
      note: "Ledger run.done observed",
      completionEvidence: {
        runId: "run-500",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(verified.kpiMet).toBe(true);
    expect(verified.completionVerified).toBe(true);
    expect(verified.status).toBe("achieved");
    expect(engine.getStatus()).toBe("achieved");
    expect(engine.getReservedCostUsd()).toBe(0);

    const reportAfterAchieved = engine.buildStatusReport();
    const afterAchievedMeasurement = engine.recordMeasurement({
      value: 100,
      note: "Stale measurement must not regress achieved status",
    });
    expect(afterAchievedMeasurement.status).toBe("achieved");
    expect(afterAchievedMeasurement.reasonCode).toBe("goal_already_achieved");
    expect(engine.buildStatusReport().kpi.currentValue).toBe(reportAfterAchieved.kpi.currentValue);
    expect(engine.buildStatusReport().iterationsCompleted).toBe(
      reportAfterAchieved.iterationsCompleted,
    );

    const afterDone = await engine.stepAction(
      {
        id: "act-after-done",
        summary: "Unnecessary extra check",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(afterDone.evaluation.decision).toBe("goal_achieved");
    expect(afterDone.dispatched).toBe(false);

    const stoppedEngine = new GoalLoopEngine({
      id: "goal-stopped",
      projectId: "proj-core",
      title: "Stopped goal",
      kpi: {
        name: "errors",
        unit: "count",
        direction: "minimize",
        baselineValue: 10,
        targetValue: 0,
        tolerance: 0,
      },
      budget: { maxCostUsd: 5, warnAtRatio: 0.8, maxIterations: 5 },
      reportIntervalMinutes: 60,
    });
    stoppedEngine.stop();
    const afterStopMeasurement = stoppedEngine.recordMeasurement({
      value: 0,
      completionEvidence: { runId: "run-stop", hasRunDoneEvent: true, cardState: "DONE" },
    });
    expect(afterStopMeasurement.status).toBe("stopped");
    expect(stoppedEngine.getStatus()).toBe("stopped");
    expect(stoppedEngine.buildStatusReport().iterationsCompleted).toBe(0);
    stoppedEngine.recordCostCall({
      callId: "call-stop-over",
      costUsd: 10,
      recordedAt: "2026-11-24T04:10:00.000Z",
    });
    expect(stoppedEngine.getStatus()).toBe("stopped");

    const afterStop = await stoppedEngine.stepAction(
      {
        id: "act-after-stop",
        summary: "Should not run",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(afterStop.evaluation.decision).toBe("stopped");
    expect(afterStop.dispatched).toBe(false);

    const rejectedEngine = new GoalLoopEngine({
      id: "goal-rejected",
      projectId: "proj-core",
      title: "Rejected escalation goal",
      kpi: {
        name: "errors",
        unit: "count",
        direction: "minimize",
        baselineValue: 10,
        targetValue: 0,
        tolerance: 0,
      },
      budget: { maxCostUsd: 5, warnAtRatio: 0.8, maxIterations: 5 },
      reportIntervalMinutes: 60,
    });
    await rejectedEngine.stepAction(
      {
        id: "act-aborted-file",
        summary: "Touch aborted.json",
        riskCategory: "unit_test",
        touchesPaths: ["aborted.json"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(rejectedEngine.getStatus()).toBe("needs_you");
    const blockedAchieve = rejectedEngine.recordMeasurement({
      value: 0,
      completionEvidence: { runId: "run-esc", hasRunDoneEvent: true, cardState: "DONE" },
    });
    expect(blockedAchieve.reasonCode).toBe("pending_escalation_unresolved");
    expect(rejectedEngine.getStatus()).toBe("needs_you");

    expect(rejectedEngine.resolveEscalation("act-aborted-file", "rejected")).toBe(true);
    expect(rejectedEngine.getStatus()).toBe("stopped");
    const afterReject = await rejectedEngine.stepAction(
      {
        id: "act-post-reject",
        summary: "Next low-risk step after rejection",
        riskCategory: "lint_check",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(afterReject.evaluation.decision).toBe("stopped");
    expect(afterReject.dispatched).toBe(false);
  });

  it("halts automated steps at consecutive_failure_cap with remaining budget/iterations and attaches redacted bounded evidence to NEEDS_YOU", async () => {
    let nowMs = Date.parse("2026-11-24T05:00:00.000Z");
    const engine = new GoalLoopEngine(
      {
        id: "goal-circuit-breaker-default",
        projectId: "proj-core",
        title: "Reduce build warnings to zero",
        kpi: {
          name: "warnings",
          unit: "count",
          direction: "minimize",
          baselineValue: 20,
          targetValue: 0,
          tolerance: 0,
        },
        budget: {
          maxCostUsd: 25,
          warnAtRatio: 0.8,
          maxIterations: 20,
        },
        reportIntervalMinutes: 60,
      },
      { now: () => nowMs },
    );

    expect(engine.definition.budget.maxConsecutiveFailures).toBe(DEFAULT_MAX_CONSECUTIVE_FAILURES);
    expect(engine.getConsecutiveFailures()).toBe(0);
    expect(engine.getLastFailureEvidence()).toBeNull();

    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => ({ accepted: true, runId: `run-${action.id}` })),
    };

    const firstStep = await engine.stepAction(
      {
        id: "act-cb-1",
        summary: "Attempt warning cleanup 1",
        riskCategory: "lint_check",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.5,
      },
      dispatcher,
    );
    expect(firstStep.dispatched).toBe(true);
    expect(engine.getReservedCostUsd()).toBe(0.5);

    const fail1 = engine.recordFailure({
      gateId: "typecheck",
      ruleId: "TS2322",
      filePath: "apps/server/src/services/search/index.ts",
      line: 42,
      runId: "run-act-cb-1",
      excerpt: "Type 'string' is not assignable to type 'number'",
    });
    expect(fail1.circuitBreakerTripped).toBe(false);
    expect(fail1.status).toBe("running");
    expect(fail1.consecutiveFailures).toBe(1);
    expect(fail1.reasonCode).toBe("failure_recorded");
    expect(engine.getReservedCostUsd()).toBe(0);

    nowMs += 10_000;
    const fail2 = engine.recordFailure({
      gateId: "vitest",
      ruleId: "assertion_failed",
      filePath: "apps/server/test/search.test.ts",
      line: 88,
      excerpt: "Expected 0 warnings, received 18",
    });
    expect(fail2.circuitBreakerTripped).toBe(false);
    expect(fail2.status).toBe("running");
    expect(fail2.consecutiveFailures).toBe(2);

    nowMs += 10_000;
    const fail3 = engine.recordFailure({
      gateId: "biome",
      ruleId: "lint/correctness/noUnusedVariables",
      filePath: "apps/server/src/services/search/index.ts",
      line: 91,
      excerpt:
        "Unexpected failure with token ghp_1234567890abcdef1234567890abcdef1234 and Authorization: Bearer secret_bearer_token_987654321",
    });
    expect(fail3.circuitBreakerTripped).toBe(true);
    expect(fail3.status).toBe("needs_you");
    expect(fail3.consecutiveFailures).toBe(3);
    expect(fail3.maxConsecutiveFailures).toBe(3);
    expect(fail3.reasonCode).toBe("consecutive_failure_cap");
    expect(fail3.escalation).toBeDefined();
    expect(fail3.escalation?.cardState).toBe("NEEDS_YOU");
    expect(fail3.escalation?.riskCategory).toBe("consecutive_failure_cap");
    expect(fail3.escalation?.reasonCode).toBe("consecutive_failure_cap");
    expect(fail3.escalation?.failureEvidence?.gateId).toBe("biome");
    expect(fail3.escalation?.failureEvidence?.ruleId).toBe("lint/correctness/noUnusedVariables");
    expect(fail3.escalation?.failureEvidence?.filePath).toBe(
      "apps/server/src/services/search/index.ts",
    );
    expect(fail3.escalation?.failureEvidence?.line).toBe(91);
    expect(fail3.escalation?.failureEvidence?.excerpt).not.toContain("ghp_");
    expect(fail3.escalation?.failureEvidence?.excerpt).not.toContain(
      "secret_bearer_token_987654321",
    );
    expect(fail3.escalation?.failureEvidence?.excerpt).toContain("[REDACTED]");

    expect(engine.getStatus()).toBe("needs_you");
    expect(engine.getRemainingBudgetUsd()).toBe(25);

    const blockedStep = await engine.stepAction(
      {
        id: "act-cb-blocked",
        summary: "Try low-risk step despite circuit breaker",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(blockedStep.dispatched).toBe(false);
    expect(blockedStep.evaluation.decision).toBe("needs_you");
    expect(blockedStep.evaluation.reasonCode).toBe("consecutive_failure_cap");
    expect(blockedStep.evaluation.escalationState).toBe("NEEDS_YOU");
    expect(dispatcher.dispatch).toHaveBeenCalledTimes(1);

    const report = engine.buildStatusReport();
    expect(report.status).toBe("needs_you");
    expect(report.consecutiveFailures).toBe(3);
    expect(report.maxConsecutiveFailures).toBe(3);
    expect(report.lastFailureEvidence?.gateId).toBe("biome");
    expect(report.pendingEscalations).toHaveLength(1);
    expect(report.pendingEscalations[0]?.failureEvidence).toEqual(report.lastFailureEvidence);
    expect(report.markdownSummary).toContain("Consecutive failures: 3 / 3");
    expect(report.markdownSummary).toContain("biome");
    expect(report.markdownSummary).not.toContain("ghp_");

    const fourthWhilePaused = engine.recordFailure({
      gateId: "extra-gate",
      excerpt: "Ignored while awaiting human resolution",
    });
    expect(fourthWhilePaused.status).toBe("needs_you");
    expect(fourthWhilePaused.circuitBreakerTripped).toBe(true);
    expect(fourthWhilePaused.consecutiveFailures).toBe(3);
    expect(engine.buildStatusReport().pendingEscalations).toHaveLength(1);
  });

  it("resets consecutive failure streak only on fresh verified run.done progress beyond tolerance and blocks replayed/failed runIds from resetting or achieving", async () => {
    const engine = new GoalLoopEngine({
      id: "goal-cb-reset",
      projectId: "proj-core",
      title: "Drop error count to 0",
      kpi: {
        name: "errors",
        unit: "count",
        direction: "minimize",
        baselineValue: 10,
        targetValue: 0,
        tolerance: 0.5,
      },
      budget: {
        maxCostUsd: 20,
        warnAtRatio: 0.8,
        maxIterations: 20,
        maxConsecutiveFailures: 3,
      },
      reportIntervalMinutes: 60,
    });

    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => ({ accepted: true, runId: `run-${action.id}` })),
    };

    for (const id of ["step-1", "step-2", "step-3", "step-4", "step-5"]) {
      await engine.stepAction(
        {
          id,
          summary: `Run ${id}`,
          riskCategory: "unit_test",
          touchesPaths: ["apps/server/src/services/search/index.ts"],
          estimatedCostUsd: 0.1,
        },
        dispatcher,
      );
    }

    engine.recordFailure({ gateId: "vitest", runId: "run-step-5", excerpt: "Failure on step-5" });
    engine.recordFailure({ gateId: "vitest", excerpt: "Failure 2" });
    expect(engine.getConsecutiveFailures()).toBe(2);

    const failedRunReplay = engine.recordMeasurement({
      value: 0,
      note: "Attempt to achieve goal using failed run-step-5",
      completionEvidence: {
        runId: "run-step-5",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(failedRunReplay.completionVerified).toBe(false);
    expect(failedRunReplay.reasonCode).toBe("unverified_run_completion");
    expect(engine.getStatus()).toBe("running");
    expect(engine.getConsecutiveFailures()).toBe(2);

    const selfReportNoRunDone = engine.recordMeasurement({
      value: 6,
      note: "Unverified self-report",
      completionEvidence: {
        runId: "run-step-1",
        hasRunDoneEvent: false,
        cardState: "WORKING",
      },
    });
    expect(selfReportNoRunDone.completionVerified).toBe(false);
    expect(engine.getConsecutiveFailures()).toBe(2);

    const unrelatedRunDone = engine.recordMeasurement({
      value: 5,
      note: "Foreign runId spoof",
      completionEvidence: {
        runId: "run-foreign-999",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(unrelatedRunDone.completionVerified).toBe(false);
    expect(engine.getConsecutiveFailures()).toBe(2);

    const flatVerified = engine.recordMeasurement({
      value: 10,
      note: "Verified run.done but zero KPI improvement",
      completionEvidence: {
        runId: "run-step-1",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(flatVerified.completionVerified).toBe(true);
    expect(engine.getConsecutiveFailures()).toBe(2);

    const subToleranceVerified = engine.recordMeasurement({
      value: 9.7,
      note: "Improvement within tolerance (0.3 <= 0.5) must not reset failure streak",
      completionEvidence: {
        runId: "run-step-2",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(subToleranceVerified.completionVerified).toBe(true);
    expect(engine.getConsecutiveFailures()).toBe(2);

    const verifiedProgress = engine.recordMeasurement({
      value: 6,
      note: "Verified run.done with KPI improvement exceeding tolerance",
      completionEvidence: {
        runId: "run-step-3",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(verifiedProgress.completionVerified).toBe(true);
    expect(engine.getConsecutiveFailures()).toBe(0);
    expect(engine.getStatus()).toBe("running");

    engine.recordFailure({ gateId: "vitest", excerpt: "Post-reset failure 1" });
    engine.recordFailure({ gateId: "vitest", excerpt: "Post-reset failure 2" });
    expect(engine.getConsecutiveFailures()).toBe(2);

    const replayedRunIdAchieve = engine.recordMeasurement({
      value: 0,
      note: "Attempt to replay already-consumed run-step-3 to achieve goal",
      completionEvidence: {
        runId: "run-step-3",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(replayedRunIdAchieve.completionVerified).toBe(false);
    expect(replayedRunIdAchieve.reasonCode).toBe("unverified_run_completion");
    expect(engine.getStatus()).toBe("running");
    expect(engine.getConsecutiveFailures()).toBe(2);

    const tripped = engine.recordFailure({ gateId: "vitest", excerpt: "Post-reset failure 3" });
    expect(tripped.circuitBreakerTripped).toBe(true);
    expect(tripped.status).toBe("needs_you");
    expect(tripped.reasonCode).toBe("consecutive_failure_cap");

    const lateProgressWhilePaused = engine.recordMeasurement({
      value: 1,
      completionEvidence: {
        runId: "run-step-4",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(lateProgressWhilePaused.reasonCode).toBe("consecutive_failure_cap");
    expect(engine.getStatus()).toBe("needs_you");
    expect(engine.getConsecutiveFailures()).toBe(3);

    const epsilonEngine = new GoalLoopEngine({
      id: "goal-cb-epsilon",
      projectId: "proj-core",
      title: "Reject infinitesimal 1e-12 epsilon resets",
      kpi: {
        name: "latency",
        unit: "ms",
        direction: "minimize",
        baselineValue: 100,
        targetValue: 50,
        tolerance: 0,
      },
      budget: {
        maxCostUsd: 10,
        warnAtRatio: 0.8,
        maxIterations: 10,
        maxConsecutiveFailures: 2,
      },
      reportIntervalMinutes: 60,
    });
    await epsilonEngine.stepAction(
      {
        id: "eps-1",
        summary: "Run eps-1",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    epsilonEngine.recordFailure({ gateId: "vitest", excerpt: "fail 1" });
    epsilonEngine.recordMeasurement({
      value: 100 - 1e-12,
      completionEvidence: { runId: "run-eps-1", hasRunDoneEvent: true, cardState: "DONE" },
    });
    expect(epsilonEngine.getConsecutiveFailures()).toBe(1);
    const epsTrip = epsilonEngine.recordFailure({ gateId: "vitest", excerpt: "fail 2" });
    expect(epsTrip.circuitBreakerTripped).toBe(true);
    expect(epsTrip.status).toBe("needs_you");
  });

  it("enforces maxConsecutiveFailures bounds (1..10), rejects reserved circuit_breaker_ action ids, counts empty/ANSI failures, tracks failures during high-risk escalations, and uses engine clock for escalatedAt", async () => {
    let clockMs = Date.parse("2026-11-24T06:00:00.000Z");
    const baseDefinition = {
      id: "goal-cb-bounds",
      projectId: "proj-core",
      title: "Validate circuit breaker config bounds",
      kpi: {
        name: "score",
        unit: "pts",
        direction: "maximize" as const,
        baselineValue: 10,
        targetValue: 100,
        tolerance: 0,
      },
      budget: {
        maxCostUsd: 10,
        warnAtRatio: 0.8,
        maxIterations: 10,
      },
      reportIntervalMinutes: 60,
    };

    for (const invalidCap of [0, -1, 11, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(() =>
        GoalDefinitionSchema.parse({
          ...baseDefinition,
          budget: { ...baseDefinition.budget, maxConsecutiveFailures: invalidCap },
        }),
      ).toThrow();
    }

    expect(() =>
      GoalProposedActionSchema.parse({
        id: "circuit_breaker_1",
        summary: "Attempt to collide with reserved circuit breaker escalation id",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      }),
    ).toThrow(/reserved circuit_breaker_ prefix/);

    const customEngine = new GoalLoopEngine(
      {
        ...baseDefinition,
        budget: { ...baseDefinition.budget, maxConsecutiveFailures: 2 },
      },
      { now: () => clockMs },
    );
    expect(customEngine.definition.budget.maxConsecutiveFailures).toBe(2);

    const dispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async (action) => ({ accepted: true, runId: `run-${action.id}` })),
    };

    const emptyFail1 = customEngine.recordFailure({
      gateId: "oom-gate",
      excerpt: "",
      recordedAt: "1999-01-01 forged",
    });
    expect(emptyFail1.circuitBreakerTripped).toBe(false);
    expect(emptyFail1.consecutiveFailures).toBe(1);
    expect(emptyFail1.lastFailureEvidence?.excerpt).toBe("(no output captured)");

    clockMs += 5_000;
    const ansiOnlyTrip = customEngine.recordFailure({
      gateId: "oom-gate",
      excerpt: "\u001b[31m\u001b[0m\u200b",
      recordedAt: "1999-01-01 forged",
    });
    expect(ansiOnlyTrip.circuitBreakerTripped).toBe(true);
    expect(ansiOnlyTrip.escalation?.actionId).toBe("circuit_breaker_1");
    expect(ansiOnlyTrip.escalation?.escalatedAt).toBe("2026-11-24T06:00:05.000Z");
    expect(ansiOnlyTrip.escalation?.failureEvidence?.recordedAt).toBe("2026-11-24T06:00:05.000Z");
    expect(ansiOnlyTrip.escalation?.failureEvidence?.excerpt).toBe("(no output captured)");
    expect(customEngine.getStatus()).toBe("needs_you");

    expect(customEngine.resolveEscalation("circuit_breaker_1", "approved")).toBe(true);
    expect(customEngine.getStatus()).toBe("running");
    expect(customEngine.getConsecutiveFailures()).toBe(0);

    const resumedStep = await customEngine.stepAction(
      {
        id: "act-resumed",
        summary: "Low-risk step after human approval",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(resumedStep.dispatched).toBe(true);

    const highRiskEsc = await customEngine.stepAction(
      {
        id: "act-high-risk",
        summary: "Touch auth path",
        riskCategory: "unit_test",
        touchesPaths: ["src/auth/login.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(highRiskEsc.evaluation.decision).toBe("needs_you");
    expect(customEngine.getStatus()).toBe("needs_you");

    const failureDuringHighRisk = customEngine.recordFailure({
      gateId: "vitest",
      runId: "run-act-resumed",
      excerpt: "In-flight run failed while high-risk escalation is pending",
    });
    expect(failureDuringHighRisk.consecutiveFailures).toBe(1);
    expect(failureDuringHighRisk.lastFailureEvidence?.gateId).toBe("vitest");
    expect(failureDuringHighRisk.circuitBreakerTripped).toBe(false);

    const tripDuringHighRisk = customEngine.recordFailure({
      gateId: "vitest",
      excerpt: "Second failure trips circuit breaker alongside high-risk escalation",
    });
    expect(tripDuringHighRisk.circuitBreakerTripped).toBe(true);
    expect(tripDuringHighRisk.escalation?.actionId).toBe("circuit_breaker_2");
    expect(customEngine.buildStatusReport().pendingEscalations).toHaveLength(2);

    expect(customEngine.resolveEscalation("act-high-risk", "approved")).toBe(true);
    expect(customEngine.getStatus()).toBe("needs_you");

    expect(customEngine.resolveEscalation("circuit_breaker_2", "rejected")).toBe(true);
    expect(customEngine.getStatus()).toBe("stopped");

    const afterStopFailure = customEngine.recordFailure({
      gateId: "lint",
      excerpt: "late failure after stop",
    });
    expect(afterStopFailure.status).toBe("stopped");
    expect(afterStopFailure.reasonCode).toBe("goal_stopped");
    expect(afterStopFailure.circuitBreakerTripped).toBe(false);

    const achievedEngine = new GoalLoopEngine({
      ...baseDefinition,
      budget: { ...baseDefinition.budget, maxConsecutiveFailures: 1 },
    });
    await achievedEngine.stepAction(
      {
        id: "act-win",
        summary: "Hit target score",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    achievedEngine.recordMeasurement({
      value: 100,
      completionEvidence: { runId: "run-act-win", hasRunDoneEvent: true, cardState: "DONE" },
    });
    expect(achievedEngine.getStatus()).toBe("achieved");
    const lateFailureOnAchieved = achievedEngine.recordFailure({
      gateId: "late-gate",
      excerpt: "must not regress achieved goal",
    });
    expect(lateFailureOnAchieved.status).toBe("achieved");
    expect(lateFailureOnAchieved.reasonCode).toBe("goal_already_achieved");
    expect(achievedEngine.getStatus()).toBe("achieved");

    const secretRunIdEngine = new GoalLoopEngine({
      ...baseDefinition,
      budget: { ...baseDefinition.budget, maxConsecutiveFailures: 2 },
    });
    const secretRunDispatcher: GoalAfDispatcher = {
      resolveActionPaths: (action) => action.touchesPaths,
      dispatch: vi.fn(async () => ({
        accepted: true,
        runId: "rk_live_0123456789abcdefXYZ",
      })),
    };
    const secretRunStep = await secretRunIdEngine.stepAction(
      {
        id: "act-secret-run",
        summary: "Dispatch run with secret-shaped runId",
        riskCategory: "unit_test",
        touchesPaths: ["apps/server/src/services/search/index.ts"],
        estimatedCostUsd: 0.1,
      },
      secretRunDispatcher,
    );
    expect(secretRunStep.dispatched).toBe(true);
    expect(secretRunIdEngine.getReservedCostUsd()).toBe(0.1);

    const secretRunFailure = secretRunIdEngine.recordFailure({
      gateId: "\u0000\u202e",
      ruleId: "r".repeat(250),
      filePath: `${"nested/".repeat(120)}file.ts`,
      runId: "rk_live_0123456789abcdefXYZ",
      excerpt: "Gate failed for secret-shaped runId",
    });
    expect(secretRunFailure.consecutiveFailures).toBe(1);
    expect(secretRunFailure.lastFailureEvidence?.gateId).toBe("unknown_gate");
    expect(secretRunFailure.lastFailureEvidence?.runId).toBe("[REDACTED]");
    expect(secretRunIdEngine.getReservedCostUsd()).toBe(0);

    const replayFailedSecretRun = secretRunIdEngine.recordMeasurement({
      value: 100,
      completionEvidence: {
        runId: "rk_live_0123456789abcdefXYZ",
        hasRunDoneEvent: true,
        cardState: "DONE",
      },
    });
    expect(replayFailedSecretRun.completionVerified).toBe(false);
    expect(replayFailedSecretRun.reasonCode).toBe("unverified_run_completion");
    expect(secretRunIdEngine.getStatus()).toBe("running");
  });

  it("redacts secrets across all evidence fields, strips ANSI/control/bidi characters safely, prevents ReDoS, and bounds evidence strictly to <= 2 KiB UTF-8", () => {
    const secretPayload = [
      "ghp_1234567890abcdef1234567890abcdef1234",
      "github_pat_11ABCDEFG_0123456789abcdefghijklmnopqrstuvwxyz",
      "glpat-abcdef1234567890abcdef",
      "npm_1234567890abcdef1234567890abcdef",
      "sk-proj-abcdefghijklmnopqrstuvwxyz123456",
      "sk_live_51H7xK2eZvKYlo2C0abcdefghijkl",
      "xai-abcdefghijklmnopqrstuvwxyz123456",
      "AKIAIOSFODNN7EXAMPLE",
      "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
      "cdc_1234567890abcdef1234567890abcdef",
      "whsec_1234567890abcdef1234567890abcdef",
      "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
      "Authorization: Bearer top_secret_bearer_value_999",
      "postgres://dbadmin:Sup3rS3cretPwd@db.internal:5432/app",
      'OPENAI_API_KEY="my-quoted-openai-key"',
      '{"password":hunter2xyz}',
      "cli --password cli_secret_pw_999 --token cli_tok_888",
      "DATABASE_PASSWORD=plain_secret_password_123",
      "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEAtokenBodySecretData\n-----END RSA PRIVATE KEY-----",
      "\u001b[31mFAIL\u001b[0m \u202eghp_\u200b999988887777666655554444\u0000",
      "\u001b[ghp_88887777666655554444333322221111aaaa",
      "x\u001b[0mghp_77776666555544443333222211110000bbbb",
    ].join("\n");

    const redacted = sanitizeGateFailureEvidence(
      {
        gateId: "vitest\u0000\u202e",
        ruleId: "Bearer leaked_rule_token_12345",
        filePath: "https://ci:s3cr3tPass@git.example.com/repo.git",
        line: 17,
        excerpt: secretPayload,
      },
      "2026-11-24T05:00:00.000Z",
    );

    const serialized = JSON.stringify(redacted);
    expect(Buffer.byteLength(serialized, "utf8")).toBeLessThanOrEqual(MAX_FAILURE_EVIDENCE_BYTES);
    expect(redacted.gateId).toBe("vitest");
    expect(redacted.ruleId).toBe("Bearer [REDACTED]");
    expect(redacted.filePath).toBe("https://ci:[REDACTED]@git.example.com/repo.git");
    expect(redacted.excerpt).toContain("FAIL");
    expect(redacted.excerpt).not.toContain("\u001b");
    expect(redacted.excerpt).not.toContain("\u202e");
    expect(redacted.excerpt).not.toContain("\u200b");
    expect(redacted.excerpt).not.toContain("\u0000");

    for (const rawSecret of [
      "ghp_1234567890abcdef1234567890abcdef1234",
      "github_pat_11ABCDEFG_0123456789abcdefghijklmnopqrstuvwxyz",
      "glpat-abcdef1234567890abcdef",
      "npm_1234567890abcdef1234567890abcdef",
      "sk-proj-abcdefghijklmnopqrstuvwxyz123456",
      "sk_live_51H7xK2eZvKYlo2C0abcdefghijkl",
      "xai-abcdefghijklmnopqrstuvwxyz123456",
      "AKIAIOSFODNN7EXAMPLE",
      "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
      "cdc_1234567890abcdef1234567890abcdef",
      "whsec_1234567890abcdef1234567890abcdef",
      "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
      "top_secret_bearer_value_999",
      "Sup3rS3cretPwd",
      "my-quoted-openai-key",
      "hunter2xyz",
      "cli_secret_pw_999",
      "cli_tok_888",
      "plain_secret_password_123",
      "MIIEowIBAAKCAQEAtokenBodySecretData",
      "999988887777666655554444",
      "88887777666655554444333322221111aaaa",
      "hp_888877776666",
      "77776666555544443333222211110000bbbb",
      "xghp_",
      "leaked_rule_token_12345",
      "s3cr3tPass",
    ]) {
      expect(serialized).not.toContain(rawSecret);
    }

    const redosEvidence = sanitizeGateFailureEvidence({
      gateId: "redos-guard",
      excerpt: `${"eyJ-".repeat(16_384)} ${"sk-".repeat(16_384)}`,
    });
    expect(Buffer.byteLength(JSON.stringify(redosEvidence), "utf8")).toBeLessThanOrEqual(
      MAX_FAILURE_EVIDENCE_BYTES,
    );

    const nulBoundarySecret = sanitizeGateFailureEvidence({
      gateId: "scan-boundary-nul",
      excerpt: `${"\u0000".repeat(65_520)}ghp_1234567890abcdef1234567890abcdef1234`,
    });
    expect(JSON.stringify(nulBoundarySecret)).not.toContain("ghp_1234");
    expect(nulBoundarySecret.excerpt).toBe("(no output captured)");

    const awsBoundarySecret = sanitizeGateFailureEvidence({
      gateId: "scan-boundary-aws",
      excerpt: `${"\u0000".repeat(65_521)}AKIAIOSFODNN7EXAMPLE`,
    });
    expect(JSON.stringify(awsBoundarySecret)).not.toContain("AKIA");
    expect(awsBoundarySecret.excerpt).toBe("(no output captured)");

    const ansiBoundarySecret = sanitizeGateFailureEvidence({
      gateId: "scan-boundary-ansi",
      excerpt: `${"\u001b[0m".repeat(16_380)}ghp_1234567890abcdef1234567890abcdef1234`,
    });
    expect(JSON.stringify(ansiBoundarySecret)).not.toContain("ghp_1234");
    expect(ansiBoundarySecret.excerpt).toBe("(no output captured)");

    const boundarySecretPrefix = "A".repeat(1900);
    const oversizedWithBoundarySecret = sanitizeGateFailureEvidence(
      {
        gateId: "tsc",
        filePath: "apps/server/src/index.ts",
        line: 5,
        excerpt: `${boundarySecretPrefix} ghp_boundarySecretToken1234567890abcdef ${"한글🔥".repeat(400)}`,
      },
      "2026-11-24T05:00:00.000Z",
    );
    const oversizedJson = JSON.stringify(oversizedWithBoundarySecret);
    expect(Buffer.byteLength(oversizedJson, "utf8")).toBeLessThanOrEqual(
      MAX_FAILURE_EVIDENCE_BYTES,
    );
    expect(Buffer.byteLength(oversizedWithBoundarySecret.excerpt, "utf8")).toBeLessThanOrEqual(
      MAX_FAILURE_EVIDENCE_BYTES,
    );
    expect(oversizedWithBoundarySecret.excerpt.endsWith("...[truncated]")).toBe(true);
    expect(oversizedJson).not.toContain("boundarySecretToken");
    expect(oversizedWithBoundarySecret.excerpt).toBe(
      oversizedWithBoundarySecret.excerpt.toWellFormed(),
    );

    const invisibleGateFallback = sanitizeGateFailureEvidence({
      gateId: "\u0000\u202e",
      excerpt: "valid excerpt",
    });
    expect(invisibleGateFallback.gateId).toBe("unknown_gate");
    expect(invisibleGateFallback.excerpt).toBe("valid excerpt");

    expect(
      sanitizeGateFailureEvidence({
        gateId: "lint",
        excerpt: "\u001b[31m\u001b[0m\u200b",
      }).excerpt,
    ).toBe("(no output captured)");

    expect(() =>
      sanitizeGateFailureEvidence({
        gateId: "lint",
        line: 0,
        excerpt: "invalid line number",
      }),
    ).toThrow();
  });
});
