import { z } from "zod";

export const WorkBoardBucketSchema = z.enum([
  "needs_you",
  "in_progress",
  "planned",
  "closed",
  "automations",
]);
export type WorkBoardBucket = z.infer<typeof WorkBoardBucketSchema>;

export const StopReasonSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("provider_backoff"),
    retryAt: z.number().int().nonnegative().nullable(),
    autoResumeEligible: z.boolean(),
  }),
  z.strictObject({
    kind: z.literal("budget_halt"),
    messageKo: z.string().min(1),
  }),
  z.strictObject({
    kind: z.literal("human_hold"),
    mode: z.enum(["held", "paused"]),
  }),
  z.strictObject({
    kind: z.literal("estop"),
    estopEpoch: z.number().int().nonnegative(),
  }),
  z.strictObject({
    kind: z.literal("capability_unavailable"),
    capability: z.string().min(1),
  }),
]);
export type StopReason = z.infer<typeof StopReasonSchema>;

export const AfWorkRowSchema = z.strictObject({
  truth: z.literal("af"),
  rowId: z.string().min(1),
  bucket: WorkBoardBucketSchema,
  botId: z.string().min(1).nullable(),
  delegationId: z.string().min(1).nullable(),
  projectId: z.string().min(1),
  afRunId: z.string().min(1).nullable(),
  cardKey: z.string().min(1),
  cardState: z.string().min(1),
  title: z.string().min(1),
  unread: z.boolean(),
  updatedAt: z.number().int().nonnegative(),
  stopReason: StopReasonSchema.nullable().optional(),
});
export type AfWorkRow = z.infer<typeof AfWorkRowSchema>;

export const BotWorkRowSchema = z.strictObject({
  truth: z.literal("bot"),
  rowId: z.string().min(1),
  bucket: WorkBoardBucketSchema,
  botId: z.string().min(1),
  runId: z.string().min(1),
  botRunState: z.string().min(1),
  deliverableSealed: z.boolean(),
  title: z.string().min(1),
  unread: z.boolean(),
  updatedAt: z.number().int().nonnegative(),
  stopReason: StopReasonSchema.nullable().optional(),
});
export type BotWorkRow = z.infer<typeof BotWorkRowSchema>;

export const WorkBoardRowSchema = z.discriminatedUnion("truth", [
  AfWorkRowSchema,
  BotWorkRowSchema,
]);
export type WorkBoardRow = z.infer<typeof WorkBoardRowSchema>;

export const BotTreeSummarySchema = z.strictObject({
  botId: z.string().min(1),
  displayName: z.string().min(1),
  workingCount: z.number().int().nonnegative(),
  needsYouCount: z.number().int().nonnegative(),
  activeRing: z.boolean(),
  estopped: z.boolean(),
});
export type BotTreeSummary = z.infer<typeof BotTreeSummarySchema>;

export const WorkBoardSnapshotSchema = z.strictObject({
  kind: z.literal("snapshot"),
  epoch: z.number().int().nonnegative(),
  seq: z.number().int().nonnegative(),
  asOf: z.number().int().nonnegative(),
  workingCount: z.number().int().nonnegative(),
  needsYouCount: z.number().int().nonnegative(),
  bots: z.array(BotTreeSummarySchema),
  rows: z.array(WorkBoardRowSchema),
  nextCursor: z.string().min(1).nullable(),
});
export type WorkBoardSnapshot = z.infer<typeof WorkBoardSnapshotSchema>;

export const WorkBoardDeltaSchema = z.strictObject({
  kind: z.literal("delta"),
  epoch: z.number().int().nonnegative(),
  seq: z.number().int().positive(),
  asOf: z.number().int().nonnegative(),
  upsertedRows: z.array(WorkBoardRowSchema).default([]),
  removedRowIds: z.array(z.string().min(1)).default([]),
  bots: z.array(BotTreeSummarySchema).optional(),
});
export type WorkBoardDelta = z.infer<typeof WorkBoardDeltaSchema>;

export const WorkBoardStreamMessageSchema = z.discriminatedUnion("kind", [
  WorkBoardSnapshotSchema,
  WorkBoardDeltaSchema,
]);
export type WorkBoardStreamMessage = z.infer<typeof WorkBoardStreamMessageSchema>;

export const VerifiedScopeItemSchema = z.strictObject({
  check: z.string().min(1),
  gitSha: z.string().regex(/^[0-9a-f]{7,40}$/),
  environment: z.string().min(1),
  result: z.string().min(1),
});
export type VerifiedScopeItem = z.infer<typeof VerifiedScopeItemSchema>;

export const UnverifiedScopeItemSchema = z.strictObject({
  check: z.string().min(1),
  reason: z.string().min(1),
});
export type UnverifiedScopeItem = z.infer<typeof UnverifiedScopeItemSchema>;

export const VerifiedScopeReceiptSchema = z.strictObject({
  verifiedScope: z.array(VerifiedScopeItemSchema),
  unverifiedScope: z.array(UnverifiedScopeItemSchema),
});
export type VerifiedScopeReceipt = z.infer<typeof VerifiedScopeReceiptSchema>;
