import {
  classifyActionRisk,
  computeActionFingerprint,
  computeKpiProgressRatio,
  isKpiTargetMet,
} from "./goal-risk";
import {
  type CostCallV2Sample,
  CostCallV2SampleSchema,
  type GoalActionEvaluation,
  type GoalDefinition,
  GoalDefinitionSchema,
  type GoalEscalationRecord,
  type GoalLedgerCompletionEvidence,
  GoalLedgerCompletionEvidenceSchema,
  type GoalLoopStatus,
  type GoalMeasurement,
  type GoalMeasurementOutcome,
  type GoalProposedAction,
  GoalProposedActionSchema,
  type GoalStatusReport,
  type HighRiskGoalCategory,
} from "./goal-types";

export { classifyActionRisk, computeKpiProgressRatio, isKpiTargetMet };

const COMPLETED_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);
const NANODOLLARS_PER_USD = 1_000_000_000;

interface ActiveReservation {
  remainingNanos: number;
  runId?: string;
}

function roundUsd(value: number): number {
  return Math.round(value * 1_000_000) / 1_000_000;
}

function toNanodollars(usd: number): number {
  return Math.round(usd * NANODOLLARS_PER_USD);
}

function fromNanodollars(nanos: number): number {
  return roundUsd(nanos / NANODOLLARS_PER_USD);
}

export interface GoalAfDispatcher {
  resolveActionPaths(action: GoalProposedAction): Promise<readonly string[]> | readonly string[];
  dispatch(
    action: GoalProposedAction,
  ): Promise<{ readonly accepted: boolean; readonly runId?: string }>;
}

export interface GoalLoopEngineOptions {
  readonly now?: () => number;
}

export class GoalLoopEngine {
  readonly definition: Readonly<GoalDefinition>;
  private readonly now: () => number;
  private readonly maxCostNanos: number;
  private status: GoalLoopStatus = "running";
  private currentValue: number;
  private iterationsCompleted = 0;
  private dispatchesCount = 0;
  private spentCostNanos = 0;
  private nextReservationSeq = 1;
  private readonly recordedCallIds = new Set<string>();
  private readonly dispatchedRunIds = new Set<string>();
  private readonly activeReservations = new Map<string, ActiveReservation>();
  private readonly measurements: GoalMeasurement[] = [];
  private readonly pendingEscalations = new Map<string, GoalEscalationRecord>();
  private readonly pendingEscalationFingerprints = new Map<string, string>();
  private readonly approvedActionFingerprints = new Map<string, string>();

  constructor(definition: GoalDefinition, opts: GoalLoopEngineOptions = {}) {
    this.definition = Object.freeze(GoalDefinitionSchema.parse(definition));
    this.now = opts.now ?? Date.now;
    this.maxCostNanos = toNanodollars(this.definition.budget.maxCostUsd);
    this.currentValue = this.definition.kpi.baselineValue;
  }

  getStatus(): GoalLoopStatus {
    return this.status;
  }

  getSpentCostUsd(): number {
    return fromNanodollars(this.spentCostNanos);
  }

  getReservedCostUsd(): number {
    return fromNanodollars(this.getReservedCostNanos());
  }

  getRemainingBudgetUsd(): number {
    const remainingNanos = Math.max(
      0,
      this.maxCostNanos - this.spentCostNanos - this.getReservedCostNanos(),
    );
    return fromNanodollars(remainingNanos);
  }

  releaseRunReservation(runId: string): number {
    let released = 0;
    for (const [key, reservation] of this.activeReservations.entries()) {
      if (reservation.runId === runId) {
        this.activeReservations.delete(key);
        released += 1;
      }
    }
    return released;
  }

  recordCostCall(sample: CostCallV2Sample): {
    readonly accepted: boolean;
    readonly spentCostUsd: number;
    readonly remainingBudgetUsd: number;
    readonly budgetExhausted: boolean;
  } {
    const validated = CostCallV2SampleSchema.parse(sample);
    if (this.recordedCallIds.has(validated.callId)) {
      return {
        accepted: false,
        spentCostUsd: this.getSpentCostUsd(),
        remainingBudgetUsd: this.getRemainingBudgetUsd(),
        budgetExhausted: this.spentCostNanos >= this.maxCostNanos,
      };
    }
    this.recordedCallIds.add(validated.callId);
    const deltaNanos = toNanodollars(validated.costUsd);
    this.spentCostNanos += deltaNanos;
    this.settleReservationsForCost(validated.runId, deltaNanos);
    const exhausted = this.spentCostNanos >= this.maxCostNanos;
    if (exhausted && this.status !== "achieved" && this.status !== "stopped") {
      this.status = "budget_exhausted";
    }
    return {
      accepted: true,
      spentCostUsd: this.getSpentCostUsd(),
      remainingBudgetUsd: this.getRemainingBudgetUsd(),
      budgetExhausted: exhausted,
    };
  }

  recordMeasurement(input: {
    readonly value: number;
    readonly measuredAt?: string;
    readonly note?: string;
    readonly completionEvidence?: GoalLedgerCompletionEvidence;
  }): GoalMeasurementOutcome {
    if (!Number.isFinite(input.value)) {
      throw new Error("Goal KPI measurement value must be a finite number");
    }
    const evidence = input.completionEvidence
      ? GoalLedgerCompletionEvidenceSchema.parse(input.completionEvidence)
      : undefined;
    const kpiMet = isKpiTargetMet(this.definition.kpi, input.value);
    const progressRatio = computeKpiProgressRatio(this.definition.kpi, input.value);
    const completionVerified =
      evidence !== undefined &&
      evidence.hasRunDoneEvent === true &&
      COMPLETED_CARD_STATES.has(evidence.cardState) &&
      this.dispatchedRunIds.has(evidence.runId);

    if (completionVerified && evidence) {
      this.releaseRunReservation(evidence.runId);
    }

    if (this.status === "achieved") {
      return {
        status: this.status,
        kpiMet: true,
        progressRatio: 1,
        completionVerified: true,
        reasonCode: "goal_already_achieved",
      };
    }

    if (this.status === "stopped") {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode: "goal_stopped",
      };
    }

    if (this.status === "budget_exhausted") {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode: "budget_cap_exceeded",
      };
    }

    const measuredAt = input.measuredAt ?? new Date(this.now()).toISOString();
    this.measurements.push(
      Object.freeze({
        value: input.value,
        measuredAt,
        ...(input.note ? { note: input.note } : {}),
        ...(evidence ? { completionEvidence: evidence } : {}),
      }),
    );
    this.currentValue = input.value;
    this.iterationsCompleted += 1;

    if (this.status === "needs_you" || this.pendingEscalations.size > 0) {
      return {
        status: this.status,
        kpiMet,
        progressRatio,
        completionVerified,
        reasonCode: "pending_escalation_unresolved",
      };
    }

    if (kpiMet) {
      if (!completionVerified) {
        return {
          status: this.status,
          kpiMet: true,
          progressRatio,
          completionVerified: false,
          reasonCode: "unverified_run_completion",
        };
      }
      this.status = "achieved";
      return {
        status: this.status,
        kpiMet: true,
        progressRatio: 1,
        completionVerified: true,
        reasonCode: "kpi_target_achieved",
      };
    }

    if (this.iterationsCompleted >= this.definition.budget.maxIterations) {
      this.status = "budget_exhausted";
      return {
        status: this.status,
        kpiMet: false,
        progressRatio,
        completionVerified,
        reasonCode: "max_iterations_reached",
      };
    }

    return {
      status: this.status,
      kpiMet: false,
      progressRatio,
      completionVerified,
      reasonCode: "iteration_recorded",
    };
  }

  evaluateAction(rawAction: GoalProposedAction): GoalActionEvaluation {
    const action = GoalProposedActionSchema.parse(rawAction);
    const spentUsd = this.getSpentCostUsd();
    const remaining = this.getRemainingBudgetUsd();
    const kpiMet = this.status === "achieved";

    if (kpiMet) {
      return {
        decision: "goal_achieved",
        reasonCode: "goal_already_achieved",
        reason: "Goal KPI target has already been verified and achieved",
        escalationState: "NONE",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: true,
      };
    }

    if (this.status === "stopped") {
      return {
        decision: "stopped",
        reasonCode: "goal_stopped",
        reason: "Goal loop has been stopped and cannot execute further actions",
        escalationState: "NONE",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    if (this.status === "needs_you" || this.pendingEscalations.size > 0) {
      return {
        decision: "needs_you",
        reasonCode: "pending_escalation_unresolved",
        reason: "Resolve pending NEEDS_YOU escalations before continuing automated steps",
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const usedIterations = Math.max(this.iterationsCompleted, this.dispatchesCount);
    if (usedIterations >= this.definition.budget.maxIterations) {
      return {
        decision: "halt_budget",
        reasonCode: "max_iterations_reached",
        reason: `Iteration count ${usedIterations} reached cap ${this.definition.budget.maxIterations}`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const committedNanos = this.spentCostNanos + this.getReservedCostNanos();
    const projectedNanos = committedNanos + toNanodollars(action.estimatedCostUsd);
    if (
      this.status === "budget_exhausted" ||
      committedNanos >= this.maxCostNanos ||
      projectedNanos > this.maxCostNanos
    ) {
      const projectedSpend = fromNanodollars(projectedNanos);
      return {
        decision: "halt_budget",
        reasonCode: "budget_cap_exceeded",
        reason: `Projected spend $${projectedSpend.toFixed(4)} exceeds cap $${this.definition.budget.maxCostUsd.toFixed(4)}`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const isForeignAbort =
      action.afOp === "abort-run" && (!action.runId || !this.dispatchedRunIds.has(action.runId));
    const risk = classifyActionRisk(action);
    const requiresApproval = isForeignAbort || risk.isHighRisk;

    if (requiresApproval) {
      const effectiveCategory = isForeignAbort ? "security_boundary" : risk.effectiveCategory;
      const approvedFingerprint = this.approvedActionFingerprints.get(action.id);
      if (approvedFingerprint && approvedFingerprint === computeActionFingerprint(action)) {
        return {
          decision: "auto_execute",
          reasonCode: "human_approved_escalation",
          reason: `Previously approved high-risk action (${effectiveCategory}) authorized for single execution`,
          escalationState: "NONE",
          effectiveRiskCategory: effectiveCategory,
          spentCostUsd: spentUsd,
          remainingBudgetUsd: remaining,
          kpiMet: false,
        };
      }
      const reasonCode = isForeignAbort
        ? "foreign_run_abort"
        : risk.unknownPaths
          ? "unknown_action_paths"
          : `high_risk_${risk.effectiveCategory}`;
      const reason = isForeignAbort
        ? `Aborting foreign run (${action.runId ?? "unknown"}) not dispatched by this goal requires human approval in NEEDS_YOU`
        : risk.unknownPaths
          ? "Action with empty or unknown target paths requires human approval in NEEDS_YOU"
          : `High-risk action (${risk.effectiveCategory}) requires human approval in NEEDS_YOU`;
      return {
        decision: "needs_you",
        reasonCode,
        reason,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: effectiveCategory,
        spentCostUsd: spentUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    return {
      decision: "auto_execute",
      reasonCode: "low_risk_within_budget",
      reason: `Low-risk action (${action.riskCategory}) approved within budget cap`,
      escalationState: "NONE",
      effectiveRiskCategory: risk.effectiveCategory,
      spentCostUsd: spentUsd,
      remainingBudgetUsd: remaining,
      kpiMet: false,
    };
  }

  async stepAction(
    rawAction: GoalProposedAction,
    dispatcher: GoalAfDispatcher,
  ): Promise<{
    readonly evaluation: GoalActionEvaluation;
    readonly dispatched: boolean;
    readonly runId?: string;
  }> {
    const parsedAction = GoalProposedActionSchema.parse(rawAction);
    const resolvedPaths = await dispatcher.resolveActionPaths(parsedAction);
    const mergedPaths = Array.from(new Set([...parsedAction.touchesPaths, ...resolvedPaths]));
    const effectiveAction = GoalProposedActionSchema.parse({
      ...parsedAction,
      touchesPaths: mergedPaths,
    });

    const evaluation = this.evaluateAction(effectiveAction);
    if (evaluation.decision === "halt_budget") {
      if (this.status !== "achieved" && this.status !== "stopped") {
        this.status = "budget_exhausted";
      }
      return { evaluation, dispatched: false };
    }
    if (evaluation.decision === "needs_you") {
      if (evaluation.reasonCode !== "pending_escalation_unresolved") {
        const risk = classifyActionRisk(effectiveAction);
        this.status = "needs_you";
        const escalation: GoalEscalationRecord = Object.freeze({
          actionId: effectiveAction.id,
          summary: effectiveAction.summary,
          riskCategory: evaluation.effectiveRiskCategory as HighRiskGoalCategory,
          triggeredByPaths: risk.triggeredPaths,
          cardState: "NEEDS_YOU",
          escalatedAt: new Date(this.now()).toISOString(),
        });
        this.pendingEscalations.set(effectiveAction.id, escalation);
        this.pendingEscalationFingerprints.set(
          effectiveAction.id,
          computeActionFingerprint(effectiveAction),
        );
      }
      return { evaluation, dispatched: false };
    }
    if (evaluation.decision !== "auto_execute") {
      return { evaluation, dispatched: false };
    }

    const usedApprovalFingerprint =
      evaluation.reasonCode === "human_approved_escalation"
        ? this.approvedActionFingerprints.get(effectiveAction.id)
        : undefined;
    if (usedApprovalFingerprint !== undefined) {
      this.approvedActionFingerprints.delete(effectiveAction.id);
    }

    const reservationKey = `res_${this.nextReservationSeq}`;
    this.nextReservationSeq += 1;
    const reservation: ActiveReservation = {
      remainingNanos: toNanodollars(effectiveAction.estimatedCostUsd),
    };
    this.activeReservations.set(reservationKey, reservation);
    this.dispatchesCount += 1;

    let result: { readonly accepted: boolean; readonly runId?: string };
    try {
      result = await dispatcher.dispatch(effectiveAction);
    } catch (err) {
      this.activeReservations.delete(reservationKey);
      this.dispatchesCount -= 1;
      if (usedApprovalFingerprint !== undefined) {
        this.approvedActionFingerprints.set(effectiveAction.id, usedApprovalFingerprint);
      }
      throw err;
    }

    if (!result.accepted) {
      this.activeReservations.delete(reservationKey);
      this.dispatchesCount -= 1;
      if (usedApprovalFingerprint !== undefined) {
        this.approvedActionFingerprints.set(effectiveAction.id, usedApprovalFingerprint);
      }
      return { evaluation, dispatched: false };
    }

    if (effectiveAction.afOp === "abort-run" && effectiveAction.runId) {
      this.activeReservations.delete(reservationKey);
      this.releaseRunReservation(effectiveAction.runId);
    } else if (result.runId) {
      this.dispatchedRunIds.add(result.runId);
      reservation.runId = result.runId;
    }

    return {
      evaluation,
      dispatched: true,
      ...(result.runId ? { runId: result.runId } : {}),
    };
  }

  resolveEscalation(actionId: string, resolution: "approved" | "rejected"): boolean {
    if (!this.pendingEscalations.delete(actionId)) return false;
    const fingerprint = this.pendingEscalationFingerprints.get(actionId);
    this.pendingEscalationFingerprints.delete(actionId);
    if (resolution === "rejected") {
      this.approvedActionFingerprints.delete(actionId);
      if (this.status !== "achieved") {
        this.status = "stopped";
      }
      return true;
    }
    if (fingerprint) {
      this.approvedActionFingerprints.set(actionId, fingerprint);
    }
    if (this.pendingEscalations.size === 0 && this.status === "needs_you") {
      this.status = "running";
    }
    return true;
  }

  stop(): void {
    if (this.status !== "achieved") {
      this.status = "stopped";
    }
  }

  buildStatusReport(nowIso = new Date(this.now()).toISOString()): GoalStatusReport {
    const spentCostUsd = this.getSpentCostUsd();
    const reservedCostUsd = this.getReservedCostUsd();
    const remainingCostUsd = this.getRemainingBudgetUsd();
    const ratioUsed =
      this.maxCostNanos > 0 ? Math.min(1, roundUsd(this.spentCostNanos / this.maxCostNanos)) : 1;
    const warningTriggered = ratioUsed >= this.definition.budget.warnAtRatio;
    const exhausted = this.spentCostNanos >= this.maxCostNanos;
    const progressRatio = computeKpiProgressRatio(this.definition.kpi, this.currentValue);
    const met = this.status === "achieved";
    const pendingEscalations = Object.freeze([...this.pendingEscalations.values()]);
    const recentMeasurements = Object.freeze(this.measurements.slice(-5));

    const lines = [
      `Goal: ${this.definition.title} (${this.definition.id})`,
      `Status: ${this.status.toUpperCase()}`,
      `KPI (${this.definition.kpi.name}): ${this.currentValue} ${this.definition.kpi.unit} (baseline ${this.definition.kpi.baselineValue}, target ${this.definition.kpi.direction} ${this.definition.kpi.targetValue}, progress ${Math.round(progressRatio * 100)}%)`,
      `Budget: $${spentCostUsd.toFixed(4)} / $${this.definition.budget.maxCostUsd.toFixed(4)} (${Math.round(ratioUsed * 100)}% used, ${this.recordedCallIds.size} cost.call v2 records)`,
      `Iterations: ${this.iterationsCompleted} / ${this.definition.budget.maxIterations}`,
      `Pending NEEDS_YOU escalations: ${pendingEscalations.length}`,
    ];

    return Object.freeze({
      goalId: this.definition.id,
      projectId: this.definition.projectId,
      title: this.definition.title,
      status: this.status,
      generatedAt: nowIso,
      kpi: Object.freeze({
        name: this.definition.kpi.name,
        unit: this.definition.kpi.unit,
        direction: this.definition.kpi.direction,
        baselineValue: this.definition.kpi.baselineValue,
        targetValue: this.definition.kpi.targetValue,
        currentValue: this.currentValue,
        progressRatio,
        met,
      }),
      budget: Object.freeze({
        spentCostUsd,
        reservedCostUsd,
        maxCostUsd: this.definition.budget.maxCostUsd,
        remainingCostUsd,
        ratioUsed,
        warningTriggered,
        exhausted,
        costCallCount: this.recordedCallIds.size,
      }),
      iterationsCompleted: this.iterationsCompleted,
      dispatchesCount: this.dispatchesCount,
      maxIterations: this.definition.budget.maxIterations,
      pendingEscalations,
      recentMeasurements,
      markdownSummary: lines.join("\n"),
    });
  }

  private getReservedCostNanos(): number {
    let sum = 0;
    for (const reservation of this.activeReservations.values()) {
      sum += reservation.remainingNanos;
    }
    return sum;
  }

  private settleReservationsForCost(runId: string | undefined, costNanos: number): void {
    let remainingToSettle = costNanos;
    if (remainingToSettle <= 0) return;
    if (runId) {
      for (const [key, reservation] of this.activeReservations.entries()) {
        if (reservation.runId !== runId) continue;
        const deducted = Math.min(reservation.remainingNanos, remainingToSettle);
        reservation.remainingNanos -= deducted;
        remainingToSettle -= deducted;
        if (reservation.remainingNanos <= 0) {
          this.activeReservations.delete(key);
        }
        if (remainingToSettle <= 0) return;
      }
      return;
    }
    for (const [key, reservation] of this.activeReservations.entries()) {
      if (reservation.runId !== undefined) continue;
      const deducted = Math.min(reservation.remainingNanos, remainingToSettle);
      reservation.remainingNanos -= deducted;
      remainingToSettle -= deducted;
      if (reservation.remainingNanos <= 0) {
        this.activeReservations.delete(key);
      }
      if (remainingToSettle <= 0) return;
    }
  }
}
