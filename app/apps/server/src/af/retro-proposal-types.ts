import { z } from "zod";

export const RETRO_RECOMMENDATION_SEVERITIES = ["high", "medium", "low"] as const;
export type RetroRecommendationSeverity = (typeof RETRO_RECOMMENDATION_SEVERITIES)[number];

export const RETRO_PROPOSAL_KINDS = [
  "gate_first_note",
  "lx_experience_draft",
  "subtract_lx_skill",
] as const;
export type RetroProposalKind = (typeof RETRO_PROPOSAL_KINDS)[number];

export const RETRO_DEVICE_CLASSES = ["J", "B"] as const;
export type RetroDeviceClass = (typeof RETRO_DEVICE_CLASSES)[number];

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
  evidence: z.string().trim().min(1).max(2_000),
  action: z.string().trim().min(1).max(2_000),
});

export type AfRetroRecommendation = z.infer<typeof AfRetroRecommendationSchema>;

export const AfRetroRunSummarySchema = z.object({
  run: z.string().trim().min(1).max(128),
  composition: z.string().trim().min(1).max(256).nullable().optional(),
  model_observed: z.string().trim().min(1).max(128).nullable().optional(),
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

export interface RetroProposalContext {
  readonly projectId: string;
  readonly modelObserved: string | null;
  readonly verifiedRunModels?: Readonly<Record<string, string | null>>;
  readonly attachedLessons?: readonly AttachedLxLesson[];
  readonly minSustainedDoneRunsForSubtraction?: number;
}

export interface GateFirstProposal {
  readonly proposalId: string;
  readonly kind: "gate_first_note";
  readonly deviceClass: "J";
  readonly severity: RetroRecommendationSeverity;
  readonly category: string;
  readonly recommendationCode: string;
  readonly title: string;
  readonly gateSuggestion: string;
  readonly evidence: string;
  readonly requiresHumanApproval: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly provenance: "ledger";
}

export interface LxExperienceDraftProposal {
  readonly proposalId: string;
  readonly kind: "lx_experience_draft";
  readonly deviceClass: "B";
  readonly severity: RetroRecommendationSeverity;
  readonly category: string;
  readonly recommendationCode: string;
  readonly lessonId: string;
  readonly targetLessonPath: string;
  readonly cue: string;
  readonly lesson: string;
  readonly evidence: string;
  readonly removeWhen: string;
  readonly modelObserved: string | null;
  readonly modelObservedUnknown: boolean;
  readonly experienceMarkdown: string;
  readonly requiresHumanApproval: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly provenance: "ledger";
}

export interface SubtractLxSkillProposal {
  readonly proposalId: string;
  readonly kind: "subtract_lx_skill";
  readonly deviceClass: "B";
  readonly severity: "low";
  readonly category: string;
  readonly lessonId: string;
  readonly attachedAtModel: string;
  readonly currentModelObserved: string;
  readonly sustainedDoneRuns: number;
  readonly evidence: string;
  readonly suggestedHumanCommand: string;
  readonly requiresHumanApproval: true;
  readonly autoApplied: false;
  readonly mutatesLedger: false;
  readonly provenance: "ledger";
}

export type RetroInboxProposal =
  | GateFirstProposal
  | LxExperienceDraftProposal
  | SubtractLxSkillProposal;

export interface RetroProposalProjection {
  readonly format: "af-retro-proposals/1";
  readonly projectId: string;
  readonly sourceFormat: "af-retro/1";
  readonly readOnly: true;
  readonly runsAnalyzed: number;
  readonly modelObserved: string | null;
  readonly proposals: readonly RetroInboxProposal[];
}
