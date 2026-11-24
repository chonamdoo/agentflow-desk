import { z } from "zod";

export const GOAL_METRIC_DIRECTIONS = ["minimize", "maximize"] as const;
export type GoalMetricDirection = (typeof GOAL_METRIC_DIRECTIONS)[number];

export const LOW_RISK_GOAL_CATEGORIES = [
  "unit_test",
  "benchmark_probe",
  "lint_check",
  "perf_profile",
  "refactor_local",
  "doc_update",
] as const;

export const HIGH_RISK_GOAL_CATEGORIES = [
  "db_migration",
  "security_boundary",
  "auth_policy",
  "secret_handling",
  "prod_deploy",
  "destructive_fs",
  "external_payment",
] as const;

export const GOAL_RISK_CATEGORIES = [
  ...LOW_RISK_GOAL_CATEGORIES,
  ...HIGH_RISK_GOAL_CATEGORIES,
] as const;

export type LowRiskGoalCategory = (typeof LOW_RISK_GOAL_CATEGORIES)[number];
export type HighRiskGoalCategory = (typeof HIGH_RISK_GOAL_CATEGORIES)[number];
export type GoalRiskCategory = (typeof GOAL_RISK_CATEGORIES)[number];

export type GoalLoopStatus = "running" | "needs_you" | "budget_exhausted" | "achieved" | "stopped";

export const GoalKpiSpecSchema = z.object({
  name: z.string().trim().min(1).max(120),
  unit: z.string().trim().min(1).max(40),
  direction: z.enum(GOAL_METRIC_DIRECTIONS),
  baselineValue: z.number().finite(),
  targetValue: z.number().finite(),
  tolerance: z.number().finite().min(0).default(0),
});

export type GoalKpiSpec = z.infer<typeof GoalKpiSpecSchema>;

export const DEFAULT_MAX_CONSECUTIVE_FAILURES = 3;
export const MIN_CONSECUTIVE_FAILURES = 1;
export const MAX_CONSECUTIVE_FAILURES = 10;
export const MAX_FAILURE_EVIDENCE_BYTES = 2048;

export const GoalBudgetCapSchema = z.object({
  maxCostUsd: z.number().finite().positive(),
  warnAtRatio: z.number().finite().gt(0).lte(1).default(0.8),
  maxIterations: z.number().int().positive().max(10_000).default(100),
  maxConsecutiveFailures: z
    .number()
    .int()
    .min(MIN_CONSECUTIVE_FAILURES)
    .max(MAX_CONSECUTIVE_FAILURES)
    .default(DEFAULT_MAX_CONSECUTIVE_FAILURES),
});

export type GoalBudgetCap = z.infer<typeof GoalBudgetCapSchema>;

export const GoalDefinitionSchema = z.object({
  id: z.string().trim().min(1).max(128),
  projectId: z.string().trim().min(1).max(128),
  title: z.string().trim().min(1).max(200),
  kpi: GoalKpiSpecSchema,
  budget: GoalBudgetCapSchema,
  reportIntervalMinutes: z.number().int().positive().max(10_080).default(60),
});

export type GoalDefinitionInput = z.input<typeof GoalDefinitionSchema>;
export type GoalDefinition = z.infer<typeof GoalDefinitionSchema>;

export const CostCallV2SampleSchema = z.object({
  callId: z.string().trim().min(1).max(160),
  runId: z.string().trim().min(1).max(128).optional(),
  costUsd: z.number().finite().min(0),
  inputTokens: z.number().int().min(0).optional(),
  outputTokens: z.number().int().min(0).optional(),
  model: z.string().trim().min(1).max(128).optional(),
  recordedAt: z.string().trim().min(1),
});

export type CostCallV2Sample = z.infer<typeof CostCallV2SampleSchema>;

export const GoalProposedActionSchema = z
  .object({
    id: z
      .string()
      .trim()
      .min(1)
      .max(128)
      .refine((id) => !id.startsWith("circuit_breaker_"), {
        message: "Action id must not use reserved circuit_breaker_ prefix",
      }),
    summary: z.string().trim().min(1).max(500),
    riskCategory: z.enum(GOAL_RISK_CATEGORIES),
    touchesPaths: z.array(z.string().trim().min(1)).default([]),
    estimatedCostUsd: z.number().finite().positive(),
    runId: z.string().trim().min(1).max(128).optional(),
    afOp: z.enum(["start", "abort-run"]).optional(),
  })
  .refine((action) => action.afOp !== "abort-run" || Boolean(action.runId), {
    message: "abort-run action requires an explicit runId",
    path: ["runId"],
  });

export type GoalProposedAction = z.infer<typeof GoalProposedActionSchema>;

export const GoalLedgerCompletionEvidenceSchema = z.object({
  runId: z.string().trim().min(1).max(128),
  hasRunDoneEvent: z.boolean(),
  cardState: z.string().trim().min(1).max(64),
});

export type GoalLedgerCompletionEvidence = z.infer<typeof GoalLedgerCompletionEvidenceSchema>;

export interface GoalMeasurement {
  readonly value: number;
  readonly measuredAt: string;
  readonly note?: string;
  readonly completionEvidence?: GoalLedgerCompletionEvidence;
}

export const GoalGateFailureEvidenceSchema = z.object({
  gateId: z.string().trim().min(1).max(128),
  ruleId: z.string().trim().min(1).max(128).optional(),
  filePath: z.string().trim().min(1).max(512).optional(),
  line: z.number().int().positive().max(10_000_000).optional(),
  excerpt: z.string().default(""),
  runId: z.string().trim().min(1).max(128).optional(),
  recordedAt: z.string().trim().min(1).max(64).optional(),
});

export type GoalGateFailureEvidenceInput = z.input<typeof GoalGateFailureEvidenceSchema>;

export interface GoalGateFailureEvidence {
  readonly gateId: string;
  readonly ruleId?: string;
  readonly filePath?: string;
  readonly line?: number;
  readonly excerpt: string;
  readonly runId?: string;
  readonly recordedAt: string;
}

export type GoalEscalationCategory = HighRiskGoalCategory | "consecutive_failure_cap";

export interface GoalEscalationRecord {
  readonly actionId: string;
  readonly summary: string;
  readonly riskCategory: GoalEscalationCategory;
  readonly reasonCode?: string;
  readonly triggeredByPaths: readonly string[];
  readonly cardState: "NEEDS_YOU";
  readonly escalatedAt: string;
  readonly failureEvidence?: GoalGateFailureEvidence;
}

export interface GoalFailureOutcome {
  readonly status: GoalLoopStatus;
  readonly circuitBreakerTripped: boolean;
  readonly consecutiveFailures: number;
  readonly maxConsecutiveFailures: number;
  readonly reasonCode: string;
  readonly lastFailureEvidence: GoalGateFailureEvidence | null;
  readonly escalation?: GoalEscalationRecord;
}

export interface GoalActionEvaluation {
  readonly decision: "auto_execute" | "needs_you" | "halt_budget" | "goal_achieved" | "stopped";
  readonly reasonCode: string;
  readonly reason: string;
  readonly escalationState: "NONE" | "NEEDS_YOU";
  readonly effectiveRiskCategory: GoalRiskCategory;
  readonly spentCostUsd: number;
  readonly remainingBudgetUsd: number;
  readonly kpiMet: boolean;
}

export interface GoalMeasurementOutcome {
  readonly status: GoalLoopStatus;
  readonly kpiMet: boolean;
  readonly progressRatio: number;
  readonly completionVerified: boolean;
  readonly reasonCode: string;
}

export interface GoalStatusReport {
  readonly goalId: string;
  readonly projectId: string;
  readonly title: string;
  readonly status: GoalLoopStatus;
  readonly generatedAt: string;
  readonly kpi: {
    readonly name: string;
    readonly unit: string;
    readonly direction: GoalMetricDirection;
    readonly baselineValue: number;
    readonly targetValue: number;
    readonly currentValue: number;
    readonly progressRatio: number;
    readonly met: boolean;
  };
  readonly budget: {
    readonly spentCostUsd: number;
    readonly reservedCostUsd: number;
    readonly maxCostUsd: number;
    readonly remainingCostUsd: number;
    readonly ratioUsed: number;
    readonly warningTriggered: boolean;
    readonly exhausted: boolean;
    readonly costCallCount: number;
  };
  readonly iterationsCompleted: number;
  readonly dispatchesCount: number;
  readonly maxIterations: number;
  readonly consecutiveFailures: number;
  readonly maxConsecutiveFailures: number;
  readonly lastFailureEvidence: GoalGateFailureEvidence | null;
  readonly pendingEscalations: readonly GoalEscalationRecord[];
  readonly recentMeasurements: readonly GoalMeasurement[];
  readonly markdownSummary: string;
}
