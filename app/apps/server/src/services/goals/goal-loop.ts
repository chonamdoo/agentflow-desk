import {
  type CostCallV2Sample,
  CostCallV2SampleSchema,
  type GoalActionEvaluation,
  type GoalDefinition,
  GoalDefinitionSchema,
  type GoalEscalationRecord,
  type GoalKpiSpec,
  type GoalLedgerCompletionEvidence,
  GoalLedgerCompletionEvidenceSchema,
  type GoalLoopStatus,
  type GoalMeasurement,
  type GoalMeasurementOutcome,
  type GoalProposedAction,
  GoalProposedActionSchema,
  type GoalRiskCategory,
  type GoalStatusReport,
  HIGH_RISK_GOAL_CATEGORIES,
  type HighRiskGoalCategory,
} from "./goal-types";

const HIGH_RISK_SET: ReadonlySet<string> = new Set(HIGH_RISK_GOAL_CATEGORIES);
const COMPLETED_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);

const DB_MIGRATION_PATH_RE =
  /(?:^|[\\/])(?:migrations?|drizzle|prisma[\\/]migrations)(?:[\\/]|$)|(?:^|[\\/])schema\.(?:ts|sql)$/i;

const SECURITY_BOUNDARY_PATH_RE =
  /(?:^|[\\/])(?:security|auth|vault|secrets?|permissions?)(?:[\\/._-]|$)|afdesk-flags\.ts$|(?:^|[\\/])\.env(?:\.|$)/i;

const AF_LEDGER_PATH_RE =
  /(?:^|[\\/])\.?agent-flow(?:[\\/]|$)|(?:^|[\\/])(?:ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)$/i;

function roundUsd(value: number): number {
  return Math.round(value * 1_000_000) / 1_000_000;
}

export function isKpiTargetMet(kpi: GoalKpiSpec, currentValue: number): boolean {
  if (!Number.isFinite(currentValue)) return false;
  if (kpi.direction === "minimize") {
    return currentValue <= kpi.targetValue + kpi.tolerance;
  }
  return currentValue >= kpi.targetValue - kpi.tolerance;
}

export function computeKpiProgressRatio(kpi: GoalKpiSpec, currentValue: number): number {
  if (!Number.isFinite(currentValue)) return 0;
  const span =
    kpi.direction === "minimize"
      ? kpi.baselineValue - kpi.targetValue
      : kpi.targetValue - kpi.baselineValue;
  if (span <= 0) {
    return isKpiTargetMet(kpi, currentValue) ? 1 : 0;
  }
  const gained =
    kpi.direction === "minimize"
      ? kpi.baselineValue - currentValue
      : currentValue - kpi.baselineValue;
  return Math.max(0, Math.min(1, Math.round((gained / span) * 10_000) / 10_000));
}

export function classifyActionRisk(action: GoalProposedAction): {
  readonly isHighRisk: boolean;
  readonly effectiveCategory: GoalRiskCategory;
  readonly triggeredPaths: readonly string[];
} {
  const dbPaths: string[] = [];
  const secPaths: string[] = [];
  for (const rawPath of action.touchesPaths) {
    if (AF_LEDGER_PATH_RE.test(rawPath) || SECURITY_BOUNDARY_PATH_RE.test(rawPath)) {
      secPaths.push(rawPath);
    } else if (DB_MIGRATION_PATH_RE.test(rawPath)) {
      dbPaths.push(rawPath);
    }
  }
  if (secPaths.length > 0) {
    return {
      isHighRisk: true,
      effectiveCategory: "security_boundary",
      triggeredPaths: Object.freeze(secPaths),
    };
  }
  if (dbPaths.length > 0) {
    return {
      isHighRisk: true,
      effectiveCategory: "db_migration",
      triggeredPaths: Object.freeze(dbPaths),
    };
  }
  if (HIGH_RISK_SET.has(action.riskCategory)) {
    return {
      isHighRisk: true,
      effectiveCategory: action.riskCategory,
      triggeredPaths: Object.freeze([]),
    };
  }
  return {
    isHighRisk: false,
    effectiveCategory: action.riskCategory,
    triggeredPaths: Object.freeze([]),
  };
}

export interface GoalAfDispatcher {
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
  private status: GoalLoopStatus = "running";
  private currentValue: number;
  private iterationsCompleted = 0;
  private spentCostUsd = 0;
  private readonly recordedCallIds = new Set<string>();
  private readonly measurements: GoalMeasurement[] = [];
  private readonly pendingEscalations = new Map<string, GoalEscalationRecord>();

  constructor(definition: GoalDefinition, opts: GoalLoopEngineOptions = {}) {
    this.definition = Object.freeze(GoalDefinitionSchema.parse(definition));
    this.now = opts.now ?? Date.now;
    this.currentValue = this.definition.kpi.baselineValue;
  }

  getStatus(): GoalLoopStatus {
    return this.status;
  }

  getSpentCostUsd(): number {
    return this.spentCostUsd;
  }

  getRemainingBudgetUsd(): number {
    return Math.max(0, roundUsd(this.definition.budget.maxCostUsd - this.spentCostUsd));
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
        spentCostUsd: this.spentCostUsd,
        remainingBudgetUsd: this.getRemainingBudgetUsd(),
        budgetExhausted: this.spentCostUsd >= this.definition.budget.maxCostUsd,
      };
    }
    this.recordedCallIds.add(validated.callId);
    this.spentCostUsd = roundUsd(this.spentCostUsd + validated.costUsd);
    const exhausted = this.spentCostUsd >= this.definition.budget.maxCostUsd;
    if (exhausted && this.status !== "achieved" && this.status !== "stopped") {
      this.status = "budget_exhausted";
    }
    return {
      accepted: true,
      spentCostUsd: this.spentCostUsd,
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
      COMPLETED_CARD_STATES.has(evidence.cardState);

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
    const remaining = this.getRemainingBudgetUsd();
    const kpiMet = this.status === "achieved";

    if (kpiMet) {
      return {
        decision: "goal_achieved",
        reasonCode: "goal_already_achieved",
        reason: "Goal KPI target has already been verified and achieved",
        escalationState: "NONE",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: this.spentCostUsd,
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
        spentCostUsd: this.spentCostUsd,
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
        spentCostUsd: this.spentCostUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const projectedSpend = roundUsd(this.spentCostUsd + action.estimatedCostUsd);
    if (
      this.status === "budget_exhausted" ||
      this.spentCostUsd >= this.definition.budget.maxCostUsd ||
      projectedSpend > this.definition.budget.maxCostUsd ||
      this.iterationsCompleted >= this.definition.budget.maxIterations
    ) {
      this.status = "budget_exhausted";
      return {
        decision: "halt_budget",
        reasonCode: "budget_cap_exceeded",
        reason: `Projected spend $${projectedSpend.toFixed(4)} exceeds cap $${this.definition.budget.maxCostUsd.toFixed(4)}`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: action.riskCategory,
        spentCostUsd: this.spentCostUsd,
        remainingBudgetUsd: remaining,
        kpiMet: false,
      };
    }

    const risk = classifyActionRisk(action);
    if (risk.isHighRisk) {
      this.status = "needs_you";
      const escalation: GoalEscalationRecord = Object.freeze({
        actionId: action.id,
        summary: action.summary,
        riskCategory: risk.effectiveCategory as HighRiskGoalCategory,
        triggeredByPaths: risk.triggeredPaths,
        cardState: "NEEDS_YOU",
        escalatedAt: new Date(this.now()).toISOString(),
      });
      this.pendingEscalations.set(action.id, escalation);
      return {
        decision: "needs_you",
        reasonCode: `high_risk_${risk.effectiveCategory}`,
        reason: `High-risk action (${risk.effectiveCategory}) requires human approval in NEEDS_YOU`,
        escalationState: "NEEDS_YOU",
        effectiveRiskCategory: risk.effectiveCategory,
        spentCostUsd: this.spentCostUsd,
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
      spentCostUsd: this.spentCostUsd,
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
    const action = GoalProposedActionSchema.parse(rawAction);
    const evaluation = this.evaluateAction(action);
    if (evaluation.decision !== "auto_execute") {
      return { evaluation, dispatched: false };
    }
    const result = await dispatcher.dispatch(action);
    return {
      evaluation,
      dispatched: result.accepted,
      ...(result.runId ? { runId: result.runId } : {}),
    };
  }

  resolveEscalation(actionId: string, resolution: "approved" | "rejected"): boolean {
    if (!this.pendingEscalations.delete(actionId)) return false;
    if (resolution === "rejected") {
      if (this.status !== "achieved") {
        this.status = "stopped";
      }
      return true;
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
    const remainingCostUsd = this.getRemainingBudgetUsd();
    const ratioUsed =
      this.definition.budget.maxCostUsd > 0
        ? Math.min(1, roundUsd(this.spentCostUsd / this.definition.budget.maxCostUsd))
        : 1;
    const warningTriggered = ratioUsed >= this.definition.budget.warnAtRatio;
    const exhausted = this.spentCostUsd >= this.definition.budget.maxCostUsd;
    const progressRatio = computeKpiProgressRatio(this.definition.kpi, this.currentValue);
    const met = this.status === "achieved";
    const pendingEscalations = Object.freeze([...this.pendingEscalations.values()]);
    const recentMeasurements = Object.freeze(this.measurements.slice(-5));

    const lines = [
      `Goal: ${this.definition.title} (${this.definition.id})`,
      `Status: ${this.status.toUpperCase()}`,
      `KPI (${this.definition.kpi.name}): ${this.currentValue} ${this.definition.kpi.unit} (baseline ${this.definition.kpi.baselineValue}, target ${this.definition.kpi.direction} ${this.definition.kpi.targetValue}, progress ${Math.round(progressRatio * 100)}%)`,
      `Budget: $${this.spentCostUsd.toFixed(4)} / $${this.definition.budget.maxCostUsd.toFixed(4)} (${Math.round(ratioUsed * 100)}% used, ${this.recordedCallIds.size} cost.call v2 records)`,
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
        spentCostUsd: this.spentCostUsd,
        maxCostUsd: this.definition.budget.maxCostUsd,
        remainingCostUsd,
        ratioUsed,
        warningTriggered,
        exhausted,
        costCallCount: this.recordedCallIds.size,
      }),
      iterationsCompleted: this.iterationsCompleted,
      maxIterations: this.definition.budget.maxIterations,
      pendingEscalations,
      recentMeasurements,
      markdownSummary: lines.join("\n"),
    });
  }
}
