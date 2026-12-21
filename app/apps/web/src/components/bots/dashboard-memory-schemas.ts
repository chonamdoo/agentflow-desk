import { z } from "zod";

const S = z.string();
const I = z.number().int();
const B = z.boolean();

export const BotDashboardFreshnessSchema = z.enum(["unknown", "fresh", "stale"]);

export const BotDashboardEvidenceSchema = z.object({
  kind: z.enum(["bot_message", "bot_page", "work_item", "approval", "memory_note", "bot_run"]),
  targetId: S,
  label: S,
  verified: B,
});

export const BotDashboardStarterSchema = z.object({
  questionId: S,
  label: S,
  prompt: S,
  autoSend: z.literal(false),
});

export const BotDashboardMilestoneSchema = z.object({
  milestoneId: S,
  title: S,
  status: z.enum(["planned", "in_progress", "completed"]),
  evidenceLinks: z.array(BotDashboardEvidenceSchema),
  codingComplete: z.literal(false),
  completionTruth: z.literal("bot_milestone"),
});

export const BotDashboardLayoutSchema = z.object({
  goal: S,
  milestones: z.array(BotDashboardMilestoneSchema),
  widgets: z.array(S),
  staleAfterSec: I,
  starterQuestions: z.array(BotDashboardStarterSchema),
});

export const BotDashboardPreviewSchema = BotDashboardLayoutSchema.extend({
  previewSha256: S,
  generatedAt: I,
  previewOnly: z.literal(true),
  confirmed: z.literal(false),
  countsAsApproval: z.literal(false),
});

export const BotDashboardConfirmedSchema = BotDashboardLayoutSchema.extend({
  layoutSha256: S,
  version: I,
  confirmedAt: I,
  confirmedBy: S,
  requestId: S,
  codingComplete: z.literal(false),
  completionTruth: z.literal("bot_milestone"),
});

export const BotDashboardMetricSchema = z.object({
  metricId: S,
  label: S,
  value: z.number().nullable(),
  valueState: z.enum(["known", "unknown"]),
  isZero: B,
  unit: S,
  updatedAt: I.nullable(),
  staleAfterSec: I,
  diagnostic: S.optional(),
  freshness: BotDashboardFreshnessSchema,
  stale: B,
});

export const BotDashboardDecisionSchema = z.object({
  itemId: S,
  title: S,
  reason: S,
  status: z.enum(["open", "resolved", "dismissed"]),
  evidenceLinks: z.array(BotDashboardEvidenceSchema),
  updatedAt: I,
});

const BotDashboardBaseSchema = z.object({
  botId: S,
  starterQuestions: z.array(BotDashboardStarterSchema),
  confirmedVersion: I,
  codingComplete: z.literal(false),
});

export const BotDashboardDeletedSchema = BotDashboardBaseSchema.extend({
  state: z.literal("deleted"),
  deletedAt: I,
  canRestore: z.literal(true),
  dashboard: z.null(),
});

export const BotDashboardActiveSchema = BotDashboardBaseSchema.extend({
  state: z.enum(["empty", "preview", "confirmed"]),
  goal: S,
  milestones: z.array(BotDashboardMilestoneSchema),
  preview: BotDashboardPreviewSchema.nullable(),
  confirmed: BotDashboardConfirmedSchema.nullable(),
  confirmedAt: I.nullish(),
  confirmedBy: S.nullish(),
  metrics: z.array(BotDashboardMetricSchema),
  decisionItems: z.array(BotDashboardDecisionSchema),
  pendingApprovalsCount: I,
  staleAfterSec: I,
  lastDataUpdatedAt: I.nullish(),
  freshness: BotDashboardFreshnessSchema,
  stale: B,
  completionTruth: z.literal("bot_milestone"),
  canRestore: B.optional(),
  createdAt: I.optional(),
  updatedAt: I.optional(),
});

export const BotDashboardSchema = z.union([BotDashboardDeletedSchema, BotDashboardActiveSchema]);

export const BotDashboardStarterDraftRequestSchema = z.strictObject({
  questionId: S.optional(),
  prompt: S.optional(),
  currentDraft: S,
  mode: z.enum(["append", "replace"]),
  explicitReplace: B,
});

export const BotDashboardStarterDraftResponseSchema = z.object({
  draft: S,
  mode: S,
  preservedExistingDraft: B,
  autoSend: z.literal(false),
  sent: z.literal(false),
  runCreated: z.literal(false),
  sideEffects: z.literal(0),
});

export const BotDashboardPreviewMilestoneInputSchema = z.strictObject({
  milestoneId: S.optional(),
  title: S.min(1),
  status: z.enum(["planned", "in_progress"]).optional(),
  evidenceLinks: z.array(BotDashboardEvidenceSchema).optional(),
});

export const BotDashboardPreviewRequestSchema = z.strictObject({
  goal: S.min(1),
  milestones: z.array(BotDashboardPreviewMilestoneInputSchema),
  widgets: z.array(S).optional(),
  staleAfterSec: I.optional(),
  starterQuestions: z.array(BotDashboardStarterSchema).optional(),
});

export const BotDashboardPreviewResponseSchema = z.object({
  botId: S,
  preview: BotDashboardPreviewSchema,
  confirmedVersion: I,
  requiresExplicitConfirm: z.literal(true),
  runCreated: z.literal(false),
});

export const BotDashboardConfirmRequestSchema = z.strictObject({
  confirm: z.literal(true),
  previewSha256: S.min(1),
  requestId: S.optional(),
  milestones: z
    .array(
      z.strictObject({
        milestoneId: S.min(1),
        title: S.optional(),
        status: z.enum(["planned", "in_progress", "completed"]).optional(),
      }),
    )
    .optional(),
});

export const BotDashboardConfirmResponseSchema = z.object({
  botId: S,
  confirmed: BotDashboardConfirmedSchema,
  confirmedVersion: I,
  confirmedAt: I,
  requestId: S,
  idempotentReplay: B,
  codingComplete: z.literal(false),
  completionTruth: z.literal("bot_milestone"),
});

export const BotDashboardMetricInputSchema = z.strictObject({
  metricId: S.min(1),
  eventKey: S.optional(),
  label: S.optional(),
  value: z.number().nullable().optional(),
  delta: z.number().optional(),
  unit: S.optional(),
  updatedAt: I.optional(),
  staleAfterSec: I.optional(),
  diagnostic: S.optional(),
});

export const BotDashboardMetricsRequestSchema = z.strictObject({
  metrics: z.array(BotDashboardMetricInputSchema).min(1),
});

export const BotDashboardMetricsResponseSchema = z.object({
  botId: S,
  metrics: z.array(BotDashboardMetricSchema),
  deduplicatedEvents: I,
  freshness: BotDashboardFreshnessSchema,
  stale: B,
});

export const BotDashboardDecisionInputSchema = z.strictObject({
  itemId: S.optional(),
  title: S.min(1),
  reason: S.optional(),
  status: z.enum(["open", "resolved", "dismissed"]).optional(),
  evidenceLinks: z.array(BotDashboardEvidenceSchema).optional(),
});

export const BotDashboardDecisionsRequestSchema = z.strictObject({
  decisionItems: z.array(BotDashboardDecisionInputSchema).min(1),
});

export const BotDashboardDecisionsResponseSchema = z.object({
  botId: S,
  decisionItems: z.array(BotDashboardDecisionSchema),
});

export const BotDashboardDeleteResponseSchema = z.object({
  ok: B,
  botId: S,
  state: z.literal("deleted"),
  deletedAt: I,
  canRestore: z.literal(true),
});

export const BotDashboardRestoreResponseSchema = z.object({
  ok: B,
  botId: S,
  restored: B,
  confirmedVersion: I,
});

export const BotDashboardRevokeResponseSchema = z.object({
  ok: B,
  botId: S,
  revoked: B,
  revokedAt: I,
});

export const BotDashboardDiagnosticsSchema = z.object({
  botId: S,
  state: S,
  confirmedVersion: I,
  freshness: BotDashboardFreshnessSchema,
  stale: B,
  codingComplete: z.literal(false),
  secretsRedacted: z.literal(true),
});

export const BotMemoryNoteSchema = z.object({
  botId: S,
  noteId: S,
  rev: I,
  title: S,
  body: S,
  bodySha256: S,
  provenance: S,
  status: S,
  sourceRunId: S.nullable(),
  sourceTaint: I,
  sourceRef: S.nullable(),
  scopeRef: S.nullable(),
  pinned: B,
  priority: I,
  expiresAt: I.nullable(),
  createdAt: I,
  updatedAt: I,
  expiryNoticeEmitted: B,
});

export const BotMemoryListSchema = z.object({
  botId: S,
  notes: z.array(BotMemoryNoteSchema),
  items: z.array(BotMemoryNoteSchema),
});

export const BotMemoryReceiptSchema = z.object({
  note: BotMemoryNoteSchema,
  memoryGeneration: I,
});

export const BotMemoryProposeResponseSchema = z.object({
  note: BotMemoryNoteSchema,
});

export const BotMemoryForgetResponseSchema = z.object({
  ok: B,
  botId: S,
  noteId: S,
  tombstoneRev: I,
  forgottenAt: I,
  memoryGeneration: I,
});

export const BotMemoryExpireResponseSchema = z.object({
  ok: B,
  botId: S,
  expiredCount: I,
  expiredNoteIds: z.array(S),
  memoryGeneration: I,
});

export const BotMemoryPackNoteSchema = z.object({
  noteId: S,
  rev: I,
  title: S,
  body: S,
  bodySha256: S,
  provenance: S,
  sourceRef: S.nullable(),
  scopeRef: S.nullable(),
  pinned: B,
  priority: I,
  updatedAt: I,
  byteLength: I,
});

export const BotMemoryPackSchema = z.object({
  botId: S,
  generatedAt: I,
  memoryGeneration: I,
  notes: z.array(BotMemoryPackNoteSchema),
  renderedText: S,
  totalBytes: I,
  estimatedTokens: I,
  memoryTokenCap: I.nullable(),
  memoryPackSha256: S,
  renderedSha256: S,
  skippedNoteIds: z.array(S),
});

export type BotDashboard = z.infer<typeof BotDashboardSchema>;
export type BotDashboardActive = z.infer<typeof BotDashboardActiveSchema>;
export type BotDashboardMetric = z.infer<typeof BotDashboardMetricSchema>;
export type BotDashboardDecision = z.infer<typeof BotDashboardDecisionSchema>;
export type BotDashboardDiagnostics = z.infer<typeof BotDashboardDiagnosticsSchema>;
export type BotDashboardStarterDraftRequest = z.infer<typeof BotDashboardStarterDraftRequestSchema>;
export type BotDashboardStarterDraftResponse = z.infer<
  typeof BotDashboardStarterDraftResponseSchema
>;
export type BotDashboardPreviewRequest = z.infer<typeof BotDashboardPreviewRequestSchema>;
export type BotDashboardPreviewResponse = z.infer<typeof BotDashboardPreviewResponseSchema>;
export type BotDashboardConfirmRequest = z.infer<typeof BotDashboardConfirmRequestSchema>;
export type BotDashboardConfirmResponse = z.infer<typeof BotDashboardConfirmResponseSchema>;
export type BotDashboardMetricsRequest = z.infer<typeof BotDashboardMetricsRequestSchema>;
export type BotDashboardMetricsResponse = z.infer<typeof BotDashboardMetricsResponseSchema>;
export type BotDashboardDecisionsRequest = z.infer<typeof BotDashboardDecisionsRequestSchema>;
export type BotDashboardDecisionsResponse = z.infer<typeof BotDashboardDecisionsResponseSchema>;
export type BotMemoryNote = z.infer<typeof BotMemoryNoteSchema>;
export type BotMemoryList = z.infer<typeof BotMemoryListSchema>;
export type BotMemoryReceipt = z.infer<typeof BotMemoryReceiptSchema>;
export type BotMemoryForgetResponse = z.infer<typeof BotMemoryForgetResponseSchema>;
export type BotMemoryExpireResponse = z.infer<typeof BotMemoryExpireResponseSchema>;
export type BotMemoryPack = z.infer<typeof BotMemoryPackSchema>;
