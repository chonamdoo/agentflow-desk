import { z } from "zod";

export const SelfImprovementProposal = z.object({
  id: z.string().min(1),
  kind: z.string(),
  deviceClass: z.string(),
  status: z.string(),
  cue: z.string(),
  lesson: z.string(),
  evidence: z.array(z.string()),
  removeWhen: z.string(),
  modelObserved: z.string().nullable(),
  reviewStatus: z.string(),
  reviewedBy: z.string().nullable(),
  cancelReason: z.string().nullable(),
  payload: z.object({
    lastReview: z.object({ decision: z.string() }).nullable().optional(),
  }),
});
export type SelfImprovementProposal = z.infer<typeof SelfImprovementProposal>;

export const SelfImprovementLesson = z.object({
  id: z.string().min(1),
  text: z.string(),
  sourceRef: z.string().nullable().optional(),
  occurrenceCount: z.number().int().nonnegative(),
  occurrenceCountLowerBound: z.boolean(),
  lastSeenAt: z.string(),
});
export type SelfImprovementLesson = z.infer<typeof SelfImprovementLesson>;

export const MAX_SELF_IMPROVEMENT_LESSON_CHARS = 300;

export const SelfImprovementAddLessonRequest = z.object({
  text: z
    .string()
    .trim()
    .min(1)
    .refine((value) => Array.from(value).length <= MAX_SELF_IMPROVEMENT_LESSON_CHARS),
  sourceRef: z.string().optional(),
});
export type SelfImprovementAddLessonRequest = z.infer<typeof SelfImprovementAddLessonRequest>;

export const SelfImprovementAddLessonResponse = z.object({
  lesson: z.union([
    z.object({
      id: z.string().min(1),
      projectId: z.string().optional(),
      key: z.string().optional(),
      forgotten: z.literal(true),
      relearned: z.literal(false),
    }),
    SelfImprovementLesson.extend({
      forgotten: z.boolean().optional(),
      relearned: z.boolean().optional(),
    }),
  ]),
});
export type SelfImprovementAddLessonResponse = z.infer<typeof SelfImprovementAddLessonResponse>;
export type SelfImprovementAddedLesson = SelfImprovementAddLessonResponse["lesson"];

export const SelfImprovementSkipReason = z.enum([
  "general_project",
  "mixed_scope_unenforceable",
  "git_unavailable",
  "outside_code_scope",
]);
export type SelfImprovementSkipReason = z.infer<typeof SelfImprovementSkipReason>;

export const SelfImprovementRefreshResult = z.looseObject({
  status: z.string().optional(),
  reasonCode: z.string().optional(),
  notice: z.string().optional(),
  message: z.string().optional(),
});
export type SelfImprovementRefreshResult = z.infer<typeof SelfImprovementRefreshResult>;

export const SelfImprovementState = z.object({
  settings: z.object({ enabled: z.boolean(), captureReviewLessons: z.boolean() }),
  proposals: z.array(SelfImprovementProposal),
  lessons: z.array(SelfImprovementLesson),
  status: z.string().optional(),
  reasonCode: z.string().optional(),
  notice: z.string().optional(),
  message: z.string().optional(),
});
export type SelfImprovementState = z.infer<typeof SelfImprovementState>;

export const SelfImprovementDecision = z.enum([
  "approve_draft",
  "request_more_evidence",
  "route_to_defect",
  "reject",
]);
export type SelfImprovementDecision = z.infer<typeof SelfImprovementDecision>;

export const SelfImprovementClass = z.enum(["A", "B", "J", "unknown"]);
export type SelfImprovementClass = z.infer<typeof SelfImprovementClass>;

export const SelfImprovementReviewRequest = z.object({
  decision: SelfImprovementDecision,
  confirmedDeviceClass: SelfImprovementClass,
  reason: z.string().optional(),
});
export type SelfImprovementReviewRequest = z.infer<typeof SelfImprovementReviewRequest>;

export const SelfImprovementProposalEnvelope = z.object({ proposal: SelfImprovementProposal });

export const SelfImprovementExport = z.object({ targetPath: z.string(), markdown: z.string() });
export type SelfImprovementExport = z.infer<typeof SelfImprovementExport>;
