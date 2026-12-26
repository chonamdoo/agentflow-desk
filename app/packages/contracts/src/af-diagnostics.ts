import { z } from "zod";

/** Core cancellation lifecycle stage inferred strictly from `af-board/1` state. */
export const AfCancellationStage = z.enum([
  "not_accepted",
  "accepted_not_promoted",
  "promoted_cleaning",
  "cleanup_done",
  "cancelled_before_start",
  "unknown",
]);
export type AfCancellationStage = z.infer<typeof AfCancellationStage>;

/** Classification distinguishing Core non-reflection, Desk UI lag, normal display, and missing clues. */
export const AfDiagnosisVerdict = z.enum([
  "core_not_reflected",
  "desk_display_delayed",
  "normal_display",
  "insufficient_evidence",
]);
export type AfDiagnosisVerdict = z.infer<typeof AfDiagnosisVerdict>;

/** Confirmed Desk-only local defect draft queued prior to Core shared intake integration. */
export const AfDiagnosticDraft = z.object({
  schema: z.literal("afdesk-defect-draft/1"),
  id: z.string().min(1),
  fingerprint: z.string().min(1),
  target: z.literal("desk"),
  reasonCode: z.string().min(1),
  projectId: z.string().min(1),
  runId: z.string().nullable(),
  requestId: z.string().nullable(),
  origin: z.string().nullable(),
  coreStage: AfCancellationStage,
  coreCardState: z.string().nullable(),
  uiCardState: z.string().nullable(),
  verdict: AfDiagnosisVerdict,
  uiDeadlineMs: z.number().nonnegative(),
  elapsedSinceBoardMs: z.number().nonnegative(),
  count: z.number().int().positive(),
});
export type AfDiagnosticDraft = z.infer<typeof AfDiagnosticDraft>;

/** Static validation finding emitted by `af` when rejecting a custom v2 YAML composition. */
export const AfCompositionFinding = z.object({
  code: z.string().min(1),
  path: z.string().optional(),
  message: z.string().min(1),
  cycle: z.array(z.string()).optional(),
  related: z.array(z.string()).optional(),
});
export type AfCompositionFinding = z.infer<typeof AfCompositionFinding>;

/** Structured pre-genesis start refusal codes surfaced by `af start` (`CONTRACTS.md` §3.4, §11, §25.4). */
export const AfStartRefusalCode = z.enum([
  "composition_invalid",
  "kit_too_old",
  "kit_upgrade_blocked",
]);
export type AfStartRefusalCode = z.infer<typeof AfStartRefusalCode>;

/** Structured refusal metadata passed through from `af start` without failing sessions (`CONTRACTS.md` §7.2). */
export const AfStartRefusalDiagnostic = z.discriminatedUnion("code", [
  z.object({
    code: z.literal("composition_invalid"),
    exitCode: z.literal(2),
    message: z.string().min(1),
    errors: z.array(AfCompositionFinding).optional(),
  }),
  z.object({
    code: z.literal("kit_too_old"),
    exitCode: z.literal(78),
    message: z.string().min(1),
  }),
  z.object({
    code: z.literal("kit_upgrade_blocked"),
    exitCode: z.literal(78),
    message: z.string().min(1),
  }),
]);
export type AfStartRefusalDiagnostic = z.infer<typeof AfStartRefusalDiagnostic>;
