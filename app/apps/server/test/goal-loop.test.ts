import { describe, expect, it, vi } from "vitest";
import {
  classifyActionRisk,
  computeKpiProgressRatio,
  type GoalAfDispatcher,
  GoalLoopEngine,
  isKpiTargetMet,
} from "../src/services/goals/goal-loop";
import { GoalProposedActionSchema } from "../src/services/goals/goal-types";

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
});
