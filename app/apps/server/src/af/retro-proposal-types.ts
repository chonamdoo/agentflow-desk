import { z } from "zod";

export const RETRO_RECOMMENDATION_SEVERITIES = ["high", "medium", "low"] as const;
export type RetroRecommendationSeverity = (typeof RETRO_RECOMMENDATION_SEVERITIES)[number];

export const RETRO_PROPOSAL_KINDS = [
  "defect_or_design_change",
  "gate_first_note",
  "lx_experience_draft",
  "subtract_lx_skill",
] as const;
export type RetroProposalKind = (typeof RETRO_PROPOSAL_KINDS)[number];

export const RETRO_DEVICE_CLASSES = ["A", "J", "B", "unknown"] as const;
export type RetroDeviceClass = (typeof RETRO_DEVICE_CLASSES)[number];

export const RETRO_PROPOSAL_STAGES = [
  "proposed",
  "staged",
  "experiment",
  "auto_attached",
  "promoted",
] as const;
export type RetroProposalStage = (typeof RETRO_PROPOSAL_STAGES)[number];

export const INCIDENT_CLASSIFICATIONS = [
  "confirmed_recurrence",
  "misclassified",
  "duplicate",
  "unobserved",
] as const;
export type IncidentClassification = (typeof INCIDENT_CLASSIFICATIONS)[number];

export class RetroProposalError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "RetroProposalError";
  }
}

const NonNegIntSchema = z.number().int().min(0);
const FiniteNonNegNumberSchema = z.number().finite().min(0);
export const SAFE_LESSON_ID_RE = /^lx-[a-z0-9][a-z0-9-]{2,63}$/;
const SAFE_CODE_RE = /^[a-z0-9][a-z0-9_.-]{0,95}$/;

export const AfRetroRecommendationSchema = z.object({
  code: z.string().trim().regex(SAFE_CODE_RE),
  severity: z.enum(RETRO_RECOMMENDATION_SEVERITIES),
  category: z.string().trim().min(1).max(64),
  targetSurface: z.string().trim().min(1).max(96).optional(),
  evidence: z.string().trim().min(1).max(2_000),
  action: z.string().trim().min(1).max(2_000),
});

export type AfRetroRecommendation = z.infer<typeof AfRetroRecommendationSchema>;

export const AfRetroRunSummarySchema = z.object({
  run: z.string().trim().min(1).max(128),
  composition: z.string().trim().min(1).max(256).nullable().optional(),
  model_observed: z.string().trim().min(1).max(128).nullable().optional(),
  models_observed: z.array(z.string().trim().min(1).max(128)).optional(),
  status: z.enum(["done", "aborted", "active"]),
  verify_total: NonNegIntSchema,
  verify_failed: NonNegIntSchema,
  verify_error: NonNegIntSchema,
  verify_unavailable: NonNegIntSchema,
  verify_incomplete: NonNegIntSchema,
  verify_invalid: NonNegIntSchema,
  verify_flaky: NonNegIntSchema,
  review_request_changes: NonNegIntSchema,
  rework_renders: NonNegIntSchema,
  calls: NonNegIntSchema,
  known_usd: FiniteNonNegNumberSchema,
  usd_missing: NonNegIntSchema,
  effort_drift_calls: NonNegIntSchema,
  skill_reads: NonNegIntSchema,
  duplicate_skill_reads: NonNegIntSchema,
  budget_over_renders: NonNegIntSchema,
});

export const AfRetroComparabilitySchema = z.object({
  status: z.enum(["withheld", "comparable"]),
  causal_claim: z.string().trim().min(1).max(64).optional(),
  reason: z.string().trim().min(1).max(128).optional(),
});

export type AfRetroComparability = z.infer<typeof AfRetroComparabilitySchema>;

export const AfRetroCohortEnvironmentSchema = z.object({
  host: z.string().max(128).optional(),
  provider: z.string().max(128).optional(),
  models_observed: z.array(z.string().trim().min(1).max(128)).optional(),
  exec_args_digest: z.string().max(128).nullable().optional(),
  base_sha: z.string().max(128).optional(),
  af_build: z.string().max(128).optional(),
});

export const AfRetroCohortSchema = z.object({
  treatment_digest: z.string().trim().min(1).max(256),
  environment: AfRetroCohortEnvironmentSchema.optional(),
  runs_started: NonNegIntSchema,
  done: NonNegIntSchema,
  aborted: NonNegIntSchema,
  active: NonNegIntSchema,
});

export type AfRetroCohort = z.infer<typeof AfRetroCohortSchema>;

export const AfRetroObservationsSchema = z.object({
  confirmed_started_runs: NonNegIntSchema,
  unreadable_runs: NonNegIntSchema.optional(),
  comparability: AfRetroComparabilitySchema,
  cohorts: z.array(AfRetroCohortSchema),
});

export type AfRetroObservations = z.infer<typeof AfRetroObservationsSchema>;

export const AfRetroReportSchema = z
  .object({
    format: z.literal("af-retro/1"),
    read_only: z.literal(true),
    run: z.string().trim().min(1).max(128).nullable(),
    runs_analyzed: NonNegIntSchema,
    outcomes: z.object({
      done: NonNegIntSchema,
      aborted: NonNegIntSchema,
      active: NonNegIntSchema,
      blocked_events: NonNegIntSchema,
      task_failures: NonNegIntSchema,
      provider_errors: NonNegIntSchema,
    }),
    verify: z.object({
      total: NonNegIntSchema,
      green: NonNegIntSchema,
      failed: NonNegIntSchema,
      error: NonNegIntSchema,
      unavailable: NonNegIntSchema,
      incomplete: NonNegIntSchema,
      invalid: NonNegIntSchema,
      flaky: NonNegIntSchema,
      contract_broken: NonNegIntSchema,
      test_first: NonNegIntSchema,
      failing_gates: z.record(z.string(), NonNegIntSchema),
    }),
    cost: z.object({
      calls: NonNegIntSchema,
      usd: FiniteNonNegNumberSchema.nullable(),
      known_usd: FiniteNonNegNumberSchema,
      usd_missing: NonNegIntSchema,
      effort_drift_calls: NonNegIntSchema,
      effort_unknown_calls: NonNegIntSchema,
      model_drift_calls: NonNegIntSchema,
    }),
    review: z.object({
      total: NonNegIntSchema,
      approve: NonNegIntSchema,
      request_changes: NonNegIntSchema,
      unavailable: NonNegIntSchema,
      rework_renders: NonNegIntSchema,
      ungrounded_findings: NonNegIntSchema,
      partial_or_failed_coverage: NonNegIntSchema,
      limit_reached: NonNegIntSchema,
      max_request_changes_per_run: NonNegIntSchema,
    }),
    skills: z.object({
      renders: NonNegIntSchema,
      budget_over_renders: NonNegIntSchema,
      truncated_renders: NonNegIntSchema,
      total_render_bytes: NonNegIntSchema,
      total_skill_bytes: NonNegIntSchema,
      skipped_skill_events: NonNegIntSchema,
      skill_reads: NonNegIntSchema,
      full_reads: NonNegIntSchema,
      partial_reads: NonNegIntSchema,
      duplicate_reads: NonNegIntSchema,
      top_read_files: z.array(
        z.object({
          skill: z.string().trim().min(1).max(128),
          file: z.string().trim().min(1).max(256),
          reads: NonNegIntSchema,
        }),
      ),
    }),
    observations: AfRetroObservationsSchema.optional(),
    runs: z.array(AfRetroRunSummarySchema),
    recommendations: z.array(AfRetroRecommendationSchema),
  })
  .refine((report) => report.runs_analyzed === report.runs.length, {
    message: "runs_analyzed must match runs.length",
    path: ["runs_analyzed"],
  })
  .refine(
    (report) =>
      report.outcomes.done === report.runs.filter((run) => run.status === "done").length &&
      report.outcomes.aborted === report.runs.filter((run) => run.status === "aborted").length &&
      report.outcomes.active === report.runs.filter((run) => run.status === "active").length,
    {
      message: "outcomes status counts must match runs[].status totals",
      path: ["outcomes"],
    },
  );

export type AfRetroReport = z.infer<typeof AfRetroReportSchema>;

export const AttachedLxLessonSchema = z.object({
  lessonId: z.string().trim().regex(SAFE_LESSON_ID_RE),
  attachedAtModel: z.string().trim().min(1).max(128),
  category: z.string().trim().min(1).max(64),
  relatedCodes: z.array(z.string().trim().regex(SAFE_CODE_RE)).min(1),
});

export type AttachedLxLesson = z.infer<typeof AttachedLxLessonSchema>;

const SAFE_PROPOSAL_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{2,127}$/;

export const ExistingRetroProposalRefSchema = z.object({
  proposalId: z.string().trim().regex(SAFE_PROPOSAL_ID_RE),
  category: z.string().trim().min(1).max(64),
  recommendationCode: z.string().trim().regex(SAFE_CODE_RE),
  priorEvidence: z.array(z.string().trim().min(1).max(2_000)).max(64),
  recurrenceCount: z.number().int().min(1).max(10_000).optional(),
});

export type ExistingRetroProposalRef = z.infer<typeof ExistingRetroProposalRefSchema>;

export interface RetroProposalContext {
  readonly projectId: string;
  readonly modelObserved: string | null;
  readonly harnessVersion?: string | null;
  readonly verifiedRunModels?: Readonly<Record<string, string | null>>;
  readonly attachedLessons?: readonly AttachedLxLesson[];
  readonly existingProposals?: readonly ExistingRetroProposalRef[];
  readonly minComparableRuns?: number;
  readonly minSustainedDoneRunsForSubtraction?: number;
}

export interface RetroProposalScope {
  readonly projectId: string;
  readonly compositions: readonly string[];
  readonly modelObserved: string | null;
  readonly harnessVersion: string | null;
}

export interface RetroMetricsSummary {
  readonly comparableRuns: number;
  readonly doneRuns: number;
  readonly abortedRuns: number;
  readonly activeRuns: number;
  readonly reworkRenders: number;
  readonly reviewRequestChanges: number;
  readonly humanInterventions: number;
  readonly totalCostCalls: number;
  readonly knownCostUsd: number;
  readonly missingCostCalls: number;
  readonly costComplete: boolean;
}

export interface DefectOrDesignChangeProposal {
  readonly proposalId: string;
  readonly kind: "defect_or_design_change";
  readonly deviceClass: "A" | "unknown";
  readonly routingTarget: "defect_or_design_change";
  readonly applyCandidate: false;
  readonly textOnly: true;
  readonly proposalStatus: "proposed";
  readonly effectVerified: false;
  readonly severity: RetroRecommendationSeverity;
  readonly category: string;
  readonly recommendationCode: string;
  readonly targetSurface: string | null;
  readonly title: string;
  readonly triggerCondition: string;
  readonly summarySentence: string;
  readonly evidence: string;
  readonly counterEvidence: string;
  readonly evidenceHistory: readonly string[];
  readonly recurrenceCount: number;
  readonly reinforcedFromProposalId: string | null;
  readonly scope: RetroProposalScope;
  readonly removeWhen: string;
  readonly requiresHumanApproval: true;
  readonly requiresNonAuthorReviewer: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly mutatesRunInput: false;
  readonly mutatesTreatmentDigest: false;
  readonly maxAllowedStage: "proposed";
  readonly provenance: "ledger";
}

export interface GateFirstProposal {
  readonly proposalId: string;
  readonly kind: "gate_first_note";
  readonly deviceClass: "J";
  readonly routingTarget: "text_proposal_only";
  readonly applyCandidate: false;
  readonly textOnly: true;
  readonly proposalStatus: "proposed";
  readonly effectVerified: false;
  readonly severity: RetroRecommendationSeverity;
  readonly category: string;
  readonly recommendationCode: string;
  readonly targetSurface: string | null;
  readonly title: string;
  readonly triggerCondition: string;
  readonly summarySentence: string;
  readonly gateSuggestion: string;
  readonly evidence: string;
  readonly counterEvidence: string;
  readonly evidenceHistory: readonly string[];
  readonly recurrenceCount: number;
  readonly reinforcedFromProposalId: string | null;
  readonly scope: RetroProposalScope;
  readonly removeWhen: string;
  readonly requiresHumanApproval: true;
  readonly requiresNonAuthorReviewer: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly mutatesRunInput: false;
  readonly mutatesTreatmentDigest: false;
  readonly maxAllowedStage: "proposed";
  readonly provenance: "ledger";
}

export interface LxExperienceDraftProposal {
  readonly proposalId: string;
  readonly kind: "lx_experience_draft";
  readonly deviceClass: "B";
  readonly routingTarget: "human_review_candidate";
  readonly applyCandidate: true;
  readonly proposalStatus: "proposed";
  readonly effectVerified: false;
  readonly severity: RetroRecommendationSeverity;
  readonly category: string;
  readonly recommendationCode: string;
  readonly targetSurface: string | null;
  readonly lessonId: string;
  readonly targetLessonPath: string;
  readonly cue: string;
  readonly triggerCondition: string;
  readonly lesson: string;
  readonly summarySentence: string;
  readonly evidence: string;
  readonly counterEvidence: string;
  readonly evidenceHistory: readonly string[];
  readonly recurrenceCount: number;
  readonly reinforcedFromProposalId: string | null;
  readonly scope: RetroProposalScope;
  readonly removeWhen: string;
  readonly modelObserved: string | null;
  readonly modelObservedUnknown: boolean;
  readonly experienceMarkdown: string;
  readonly requiresHumanApproval: true;
  readonly requiresNonAuthorReviewer: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly mutatesRunInput: false;
  readonly mutatesTreatmentDigest: false;
  readonly maxAllowedStage: "proposed";
  readonly provenance: "ledger";
}

export interface SubtractLxSkillProposal {
  readonly proposalId: string;
  readonly kind: "subtract_lx_skill";
  readonly deviceClass: "B";
  readonly routingTarget: "human_review_candidate";
  readonly applyCandidate: true;
  readonly proposalStatus: "proposed";
  readonly effectVerified: false;
  readonly severity: "low";
  readonly category: string;
  readonly lessonId: string;
  readonly triggerCondition: string;
  readonly summarySentence: string;
  readonly removeWhen: string;
  readonly attachedAtModel: string;
  readonly currentModelObserved: string;
  readonly sustainedDoneRuns: number;
  readonly evidence: string;
  readonly counterEvidence: string;
  readonly scope: RetroProposalScope;
  readonly suggestedHumanCommand: string;
  readonly requiresHumanApproval: true;
  readonly requiresNonAuthorReviewer: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly mutatesRunInput: false;
  readonly mutatesTreatmentDigest: false;
  readonly maxAllowedStage: "proposed";
  readonly provenance: "ledger";
}

export type RetroInboxProposal =
  | DefectOrDesignChangeProposal
  | GateFirstProposal
  | LxExperienceDraftProposal
  | SubtractLxSkillProposal;

export interface RetroObservationsSummary {
  readonly confirmedStartedRuns: number;
  readonly unreadableRuns: number;
  readonly cohortCount: number;
  readonly comparabilityStatus: "withheld" | "comparable";
  readonly comparabilityReason: string | null;
}

export interface RetroProposalProjection {
  readonly format: "af-retro-proposals/1";
  readonly projectId: string;
  readonly sourceFormat: "af-retro/1";
  readonly readOnly: true;
  readonly llmCallsUsed: 0;
  readonly runsAnalyzed: number;
  readonly modelObserved: string | null;
  readonly metricsSummary: RetroMetricsSummary;
  readonly observationsSummary: RetroObservationsSummary | null;
  readonly judgmentHeld: boolean;
  readonly holdReasons: readonly string[];
  readonly maxAllowedStage: "proposed";
  readonly mutatesRunInput: false;
  readonly mutatesLedger: false;
  readonly mutatesTreatmentDigest: false;
  readonly mutatesEvalCriteria: false;
  readonly proposals: readonly RetroInboxProposal[];
}

export const RetroProposalReviewInputSchema = z
  .object({
    proposal: z
      .object({
        proposalId: z.string().trim().regex(SAFE_PROPOSAL_ID_RE),
        deviceClass: z.enum(RETRO_DEVICE_CLASSES),
      })
      .strict(),
    confirmedDeviceClass: z.enum(RETRO_DEVICE_CLASSES),
    authorId: z.string().trim().min(1).max(128),
    reviewerId: z.string().trim().min(1).max(128),
    decision: z.enum(["approve_draft", "reject", "route_to_defect", "request_more_evidence"]),
    intent: z.enum(["text_note", "apply_candidate"]).optional(),
    targetStage: z.enum(RETRO_PROPOSAL_STAGES).optional(),
  })
  .strict();

export type RetroProposalReviewInput = z.infer<typeof RetroProposalReviewInputSchema>;

export interface RetroProposalReviewResult {
  readonly allowed: boolean;
  readonly code:
    | "review_recorded"
    | "invalid_review_input"
    | "self_approval_forbidden"
    | "stage_locked_before_m7_g7"
    | "class_a_or_unknown_must_route_to_defect"
    | "class_j_text_proposal_only"
    | "device_class_confirmation_mismatch"
    | "invalid_reviewer_or_author";
  readonly proposalId: string;
  readonly resultingStatus: "proposed" | "rejected" | "routed_to_defect" | "held_for_evidence";
  readonly maxAllowedStage: "proposed";
  readonly mutatesRunInput: false;
  readonly mutatesLedger: false;
  readonly mutatesTreatmentDigest: false;
  readonly mutatesEvalCriteria: false;
  readonly message: string;
}

export const StartedRunCohortEntrySchema = z.object({
  runId: z.string().trim().min(1).max(128),
  status: z.enum(["done", "aborted", "active"]),
  startedAt: z.string().trim().min(1).max(64),
  modelObserved: z.string().trim().min(1).max(128).nullable().optional(),
  composition: z.string().trim().min(1).max(256).nullable().optional(),
});

export type StartedRunCohortEntry = z.infer<typeof StartedRunCohortEntrySchema>;

export const DeskIncidentLinkSchema = z.object({
  incidentId: z.string().trim().min(1).max(128),
  runId: z.string().trim().min(1).max(128),
  ownerConfirmed: z.boolean(),
  classification: z.enum(INCIDENT_CLASSIFICATIONS),
  linkedIssueId: z.string().trim().min(1).max(128).nullable().optional(),
  linkedRegressionTestId: z.string().trim().min(1).max(256).nullable().optional(),
  linkedPrId: z.string().trim().min(1).max(128).nullable().optional(),
  deploymentSampleId: z.string().trim().min(1).max(128).nullable().optional(),
});

export type DeskIncidentLink = z.infer<typeof DeskIncidentLinkSchema>;

export const IncidentCohortLinkageInputSchema = z.object({
  projectId: z.string().trim().min(1).max(128),
  cohortScope: z.literal("all_started_runs"),
  totalStartedRuns: NonNegIntSchema,
  startedRuns: z.array(StartedRunCohortEntrySchema).max(10_000),
  incidents: z.array(DeskIncidentLinkSchema).max(10_000),
  deployedSampleRunIds: z.array(z.string().trim().min(1).max(128)).max(10_000).optional(),
});

export type IncidentCohortLinkageInput = z.infer<typeof IncidentCohortLinkageInputSchema>;

export interface IncidentCohortLinkageReport {
  readonly format: "af-retro-incident-cohort/1";
  readonly projectId: string;
  readonly readOnly: true;
  readonly startedRunCohort: {
    readonly totalStarted: number;
    readonly done: number;
    readonly aborted: number;
    readonly active: number;
    readonly includesNonDoneRuns: boolean;
    readonly linkedRunCount: number;
  };
  readonly incidentBreakdown: {
    readonly confirmedRecurrenceCount: number;
    readonly misclassifiedOrDuplicateCount: number;
    readonly unobservedCount: number;
    readonly unconfirmedCount: number;
    readonly unmatchedRunIncidentCount: number;
  };
  readonly linkedArtifacts: {
    readonly confirmedIssueCount: number;
    readonly regressionTestCount: number;
    readonly prCount: number;
    readonly countsAreNotEffectProof: true;
  };
  readonly deployedSample: {
    readonly deployedRunCount: number;
    readonly verifiedDeployedRunIds: readonly string[];
  };
  readonly effectStatus: "unverified_no_deployed_sample" | "observed_pending_controlled_eval";
  readonly effectVerified: false;
  readonly effectDeclared: false;
  readonly maxAllowedStage: "proposed";
  readonly mutatesRunInput: false;
  readonly mutatesLedger: false;
  readonly mutatesTreatmentDigest: false;
  readonly mutatesEvalCriteria: false;
}
