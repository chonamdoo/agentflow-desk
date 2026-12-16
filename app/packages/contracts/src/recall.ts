import { z } from "zod";
import { Id } from "./common";

export const RECALL_MAX_QUOTE_REFS = 8;
export const RECALL_MAX_EXCLUDED_MEMORY_IDS = 64;
export const RECALL_SPEAKER_OWNER = "owner";

export const RecallVisibilityScope = z.string().min(1);

export const OwnerTranscriptSearchHit = z.object({
  sessionId: Id,
  threadId: Id,
  itemId: Id,
  anchorItemId: Id,
  kind: z.string(),
  speakerOrigin: z.string(),
  projectId: Id.nullable(),
  visibilityScope: RecallVisibilityScope,
  snippet: z.string(),
  createdAt: z.string(),
});
export type OwnerTranscriptSearchHit = z.infer<typeof OwnerTranscriptSearchHit>;

export const OwnerTranscriptSearchResponse = z.object({
  query: z.string(),
  hits: z.array(OwnerTranscriptSearchHit),
  nextCursor: z.string().nullable(),
});
export type OwnerTranscriptSearchResponse = z.infer<typeof OwnerTranscriptSearchResponse>;

export const ContentSha256 = z.string().regex(/^[0-9a-f]{64}$/);

export const OwnerItemSource = z.object({
  sessionId: Id,
  threadId: Id,
  itemId: Id,
  kind: z.string(),
  speakerOrigin: z.string(),
  projectId: Id.nullable(),
  visibilityScope: RecallVisibilityScope,
  contentRevision: z.int().nonnegative(),
  contentSha256: ContentSha256,
  text: z.string(),
  createdAt: z.string(),
  updatedAt: z.string(),
});
export type OwnerItemSource = z.infer<typeof OwnerItemSource>;

export const QuoteRef = z.object({
  sessionId: Id,
  itemId: Id,
  contentRevision: z.int().nonnegative(),
  contentSha256: ContentSha256,
});
export type QuoteRef = z.infer<typeof QuoteRef>;

export const QuoteRefs = z.array(QuoteRef).min(1).max(RECALL_MAX_QUOTE_REFS);

export const ExcludeMemoryIds = z.array(Id).max(RECALL_MAX_EXCLUDED_MEMORY_IDS);

export const RecallMemoryStatus = z.enum(["active", "revoked", "superseded", "invalidated"]);
export type RecallMemoryStatus = z.infer<typeof RecallMemoryStatus>;

export const RecallMemory = z.object({
  memoryId: Id,
  approvedBy: z.string(),
  sourceSessionId: Id,
  sourceItemId: Id,
  contentRevision: z.int().nonnegative(),
  contentSha256: ContentSha256,
  projectId: Id.nullable(),
  targetKind: z.string(),
  visibilityScope: RecallVisibilityScope,
  pinned: z.boolean(),
  approvedAt: z.string(),
  status: RecallMemoryStatus,
  supersedesId: Id.nullable(),
  statusReason: z.string().nullable(),
  updatedAt: z.string(),
});
export type RecallMemory = z.infer<typeof RecallMemory>;

export const RecallSkippedMemory = z.object({ memoryId: Id, reasonCode: z.string() });
export type RecallSkippedMemory = z.infer<typeof RecallSkippedMemory>;

export const RecallNextSessionPlan = z.object({
  memoryIds: z.array(Id),
  skipped: z.array(RecallSkippedMemory),
  totalBytes: z.int().nonnegative(),
});
export type RecallNextSessionPlan = z.infer<typeof RecallNextSessionPlan>;

export const RecallMemoryListResponse = z.object({
  items: z.array(RecallMemory),
  nextSession: RecallNextSessionPlan.nullable(),
});
export type RecallMemoryListResponse = z.infer<typeof RecallMemoryListResponse>;

export const ApproveRecallMemoryRequest = QuoteRef.extend({
  pinned: z.boolean().optional(),
  supersedesId: Id.optional(),
  targetKind: z.literal("new_session").optional(),
});
export type ApproveRecallMemoryRequest = z.infer<typeof ApproveRecallMemoryRequest>;

export const ApproveRecallMemoryResponse = z.object({
  memory: RecallMemory,
  duplicate: z.boolean(),
  supersededId: Id.nullable(),
});
export type ApproveRecallMemoryResponse = z.infer<typeof ApproveRecallMemoryResponse>;

export const RecallMemoryResponse = z.object({ memory: RecallMemory });
export type RecallMemoryResponse = z.infer<typeof RecallMemoryResponse>;

export const RevokeRecallMemoryResponse = z.object({
  memory: RecallMemory,
  alreadyRevoked: z.boolean(),
});
export type RevokeRecallMemoryResponse = z.infer<typeof RevokeRecallMemoryResponse>;

export const RecallErrorCode = z.enum([
  "source_revision_mismatch",
  "source_item_not_found",
  "approval_revoked",
  "idempotency_key_conflict",
  "cross_scope_recall_forbidden",
  "recall_budget_exceeded",
  "recall_permission_denied",
  "recall_memory_not_found",
  "capability_unavailable",
  "forbidden",
  "unauthorized",
]);
export type RecallErrorCode = z.infer<typeof RecallErrorCode>;

export function quoteRefOf(source: OwnerItemSource): QuoteRef {
  return {
    sessionId: source.sessionId,
    itemId: source.itemId,
    contentRevision: source.contentRevision,
    contentSha256: source.contentSha256,
  };
}
