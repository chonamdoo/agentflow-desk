import { describe, expect, it, vi } from "vitest";
import {
  classifyActionRisk,
  computeKpiProgressRatio,
  type GoalAfDispatcher,
  GoalLoopEngine,
  isKpiTargetMet,
} from "../src/services/goals/goal-loop";

describe("P3-3 Cognition Goal/Job KPI Loop Engine (B1, B2)", () => {
  it("tracks minimize/maximize KPI targets, deduplicates cost.call v2 spend, and enforces hard USD budget cap", async () => {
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
  });

  it("forces db_migration, security_boundary, and mislabeled sensitive paths to NEEDS_YOU and blocks further auto steps until resolved", async () => {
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

    const dispatcher: GoalAfDispatcher = {
      dispatch: vi.fn(async () => ({ accepted: true })),
    };

    const migrationStep = await engine.stepAction(
      {
        id: "act-db-1",
        summary: "Add index migration on sessions table",
        riskCategory: "db_migration",
        touchesPaths: ["apps/server/drizzle/0024_add_idx.sql"],
        estimatedCostUsd: 0.2,
      },
      dispatcher,
    );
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

    const mislabeledSecurity = classifyActionRisk({
      id: "act-sneaky-1",
      summary: "Minor refactor",
      riskCategory: "refactor_local",
      touchesPaths: ["apps/server/src/afdesk-flags.ts"],
      estimatedCostUsd: 0.1,
    });
    expect(mislabeledSecurity.isHighRisk).toBe(true);
    expect(mislabeledSecurity.effectiveCategory).toBe("security_boundary");
    expect(mislabeledSecurity.triggeredPaths).toEqual(["apps/server/src/afdesk-flags.ts"]);

    const mislabeledStep = await engine.stepAction(
      {
        id: "act-sneaky-2",
        summary: "Touch ledger file directly",
        riskCategory: "unit_test",
        touchesPaths: [".agent-flow/ledger.jsonl"],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(mislabeledStep.evaluation.decision).toBe("needs_you");
    expect(mislabeledStep.evaluation.effectiveRiskCategory).toBe("security_boundary");
    expect(mislabeledStep.dispatched).toBe(false);
    expect(dispatcher.dispatch).not.toHaveBeenCalled();

    const report = engine.buildStatusReport();
    expect(report.pendingEscalations).toHaveLength(1);
    expect(report.pendingEscalations[0]?.cardState).toBe("NEEDS_YOU");
  });

  it("refuses to mark goal achieved without ledger run.done evidence and halts after stop() (B2)", async () => {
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

    const dispatcher: GoalAfDispatcher = {
      dispatch: vi.fn(async () => ({ accepted: true })),
    };
    const afterDone = await engine.stepAction(
      {
        id: "act-after-done",
        summary: "Unnecessary extra check",
        riskCategory: "unit_test",
        touchesPaths: [],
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
        touchesPaths: [],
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
        touchesPaths: [],
        estimatedCostUsd: 0.1,
      },
      dispatcher,
    );
    expect(afterReject.evaluation.decision).toBe("stopped");
    expect(afterReject.dispatched).toBe(false);
  });
});
