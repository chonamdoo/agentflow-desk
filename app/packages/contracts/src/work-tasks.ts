import { z } from "zod";

export const WORK_TASKS_SCHEMA = "desk-work-tasks/1" as const;
export const WORK_TASK_SKILL_EVIDENCE_SCHEMA = 1 as const;

const SKILL_MCP_NAME_RE = /^[a-z0-9-]{1,64}$/;
const SAFE_PROVIDER_ID_RE = /^[a-z0-9][a-z0-9._-]{0,63}$/;
const SAFE_REASON_CODE_RE = /^[a-z0-9][a-z0-9_:-]{0,63}$/;
const CATALOG_SOURCE_RE = /^[a-z0-9][a-z0-9._:-]{0,63}$/;
const LOWER_HEX_64_RE = /^[0-9a-f]{64}$/;
const HOST_META_MAX_BYTES = 64;
const UNSAFE_META_CHAR_RE = /[\s<>\p{Cc}\p{Default_Ignorable_Code_Point}]/u;

function utf8ByteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

function isSafeCatalogSource(value: string): boolean {
  return (
    utf8ByteLength(value) <= HOST_META_MAX_BYTES &&
    CATALOG_SOURCE_RE.test(value) &&
    !value.includes("..")
  );
}

function isSafeCatalogVersion(value: string): boolean {
  return (
    value.length > 0 &&
    utf8ByteLength(value) <= HOST_META_MAX_BYTES &&
    value !== "." &&
    !value.includes("..") &&
    !value.includes("/") &&
    !value.includes("\\") &&
    !UNSAFE_META_CHAR_RE.test(value)
  );
}

function isSafeProviderId(value: string): boolean {
  return SAFE_PROVIDER_ID_RE.test(value) && !value.includes("..");
}

function isSafeReasonCode(value: string): boolean {
  return SAFE_REASON_CODE_RE.test(value) && !value.includes("..");
}

const SafeReasonCodeSchema = z.string().refine(isSafeReasonCode);
const SafeCatalogSourceSchema = z.string().refine(isSafeCatalogSource);
const SafeCatalogVersionSchema = z.string().refine(isSafeCatalogVersion);
const SafeHex64Schema = z.string().regex(LOWER_HEX_64_RE);
const SafePositiveIntSchema = z.number().int().positive();
const SafeNonNegativeIntSchema = z.number().int().nonnegative();

export const WorkTaskSkillDeliveryStatusSchema = z.enum([
  "listed",
  "delivered",
  "failed",
  "unobservable",
]);
export type WorkTaskSkillDeliveryStatus = z.infer<typeof WorkTaskSkillDeliveryStatusSchema>;

export const WorkTaskSkillTransportSchema = z.enum([
  "host",
  "stdio",
  "stdio_config",
  "sandboxed_stdio",
  "unknown",
]);
export type WorkTaskSkillTransport = z.infer<typeof WorkTaskSkillTransportSchema>;

export const WorkTaskSkillDeliveryChannelSchema = z.enum(["staged_path", "inline_body", "mcp"]);
export type WorkTaskSkillDeliveryChannel = z.infer<typeof WorkTaskSkillDeliveryChannelSchema>;

export const WorkTaskSkillEvidenceCountsSchema = z.object({
  listAllowedCount: SafeNonNegativeIntSchema,
  listDeniedCount: SafeNonNegativeIntSchema,
  bodyReadAllowedCount: SafeNonNegativeIntSchema,
  bodyReadDeniedCount: SafeNonNegativeIntSchema,
  bodyDeliveredAllowedCount: SafeNonNegativeIntSchema,
  bodyDeliveredDeniedCount: SafeNonNegativeIntSchema,
  refReadAllowedCount: SafeNonNegativeIntSchema,
  refReadDeniedCount: SafeNonNegativeIntSchema,
  refDeliveredAllowedCount: SafeNonNegativeIntSchema,
  refDeliveredDeniedCount: SafeNonNegativeIntSchema,
  otherReadDeniedCount: SafeNonNegativeIntSchema,
  otherDeliveredDeniedCount: SafeNonNegativeIntSchema,
  unmatchedDeliveryCount: SafeNonNegativeIntSchema,
  pendingReadCount: SafeNonNegativeIntSchema,
});
export type WorkTaskSkillEvidenceCounts = z.infer<typeof WorkTaskSkillEvidenceCountsSchema>;

export const WorkTaskSkillEvidenceEntrySchema = z
  .object({
    skillId: z.string().regex(SKILL_MCP_NAME_RE),
    status: WorkTaskSkillDeliveryStatusSchema,
    bodyStatus: WorkTaskSkillDeliveryStatusSchema,
    referenceStatus: WorkTaskSkillDeliveryStatusSchema.nullable().catch(null),
    source: SafeCatalogSourceSchema.nullable().catch(null),
    version: SafeCatalogVersionSchema.nullable().catch(null),
    approvalVersion: SafePositiveIntSchema.nullable().catch(null),
    bodyBytes: SafeNonNegativeIntSchema.nullable().catch(null),
    bodySha256: SafeHex64Schema.nullable().catch(null),
    referenceBytes: SafeNonNegativeIntSchema.nullable().catch(null),
    reason: SafeReasonCodeSchema.nullable().catch(null),
    deliveryChannel: WorkTaskSkillDeliveryChannelSchema.nullable().catch(null),
    hostRead: z.boolean(),
    bodyDeliveredToWorker: z.boolean(),
    workerReadConfirmed: z.literal(false),
    workerReadStatus: z.literal("unobservable"),
    missing: z.boolean(),
    truncated: z.boolean(),
    unobservable: z.boolean(),
  })
  .transform((entry) => {
    const bodyDelivered = entry.bodyStatus === "delivered";
    const referenceDelivered = entry.referenceStatus === "delivered";
    const hasSource =
      bodyDelivered ||
      (entry.deliveryChannel === "inline_body" &&
        entry.bodyDeliveredToWorker &&
        !entry.missing &&
        entry.status !== "failed");
    return {
      ...entry,
      source: hasSource ? entry.source : null,
      version: hasSource ? entry.version : null,
      approvalVersion: bodyDelivered ? entry.approvalVersion : null,
      bodyBytes: bodyDelivered ? entry.bodyBytes : null,
      bodySha256: bodyDelivered ? entry.bodySha256 : null,
      referenceBytes: referenceDelivered ? entry.referenceBytes : null,
    };
  });
export type WorkTaskSkillEvidenceEntry = z.infer<typeof WorkTaskSkillEvidenceEntrySchema>;

export const WorkTaskSkillEvidenceSchema = z.object({
  schema: z.literal(WORK_TASK_SKILL_EVIDENCE_SCHEMA),
  status: WorkTaskSkillDeliveryStatusSchema,
  reason: SafeReasonCodeSchema.nullable().catch(null),
  attempt: SafePositiveIntSchema,
  turnId: z.string().min(1).max(128).nullable().catch(null),
  provider: z.string().refine(isSafeProviderId).catch("unknown"),
  skillTransport: WorkTaskSkillTransportSchema.catch("unknown"),
  resumed: z.boolean(),
  compacted: z.boolean(),
  promptDispatched: z.boolean(),
  inlineBodiesSent: z.boolean(),
  promptTruncated: z.boolean(),
  catalogAttached: z.boolean(),
  catalogUnobservable: z.boolean(),
  eventsTruncated: z.boolean(),
  revoked: z.boolean(),
  revokedWithPendingReads: z.boolean(),
  snapshotSha256: SafeHex64Schema.nullable().catch(null),
  projectApprovalVersion: SafePositiveIntSchema.nullable().catch(null),
  workerReadConfirmed: z.literal(false),
  workerReadStatus: z.literal("unobservable"),
  counts: WorkTaskSkillEvidenceCountsSchema,
  skills: z.array(WorkTaskSkillEvidenceEntrySchema),
});
export type WorkTaskSkillEvidence = z.infer<typeof WorkTaskSkillEvidenceSchema>;

export function parseWorkTaskSkillEvidence(raw: unknown): WorkTaskSkillEvidence | null {
  const parsed = WorkTaskSkillEvidenceSchema.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

export function sumSkillEvidenceFailureCounts(counts: WorkTaskSkillEvidenceCounts): number {
  return (
    counts.listDeniedCount +
    counts.bodyReadDeniedCount +
    counts.bodyDeliveredDeniedCount +
    counts.refReadDeniedCount +
    counts.refDeliveredDeniedCount +
    counts.otherReadDeniedCount +
    counts.otherDeliveredDeniedCount +
    counts.unmatchedDeliveryCount
  );
}

export const WorkTaskSummarySchema = z.looseObject({
  id: z.string().min(1),
  title: z.string().min(1),
  status: z.string().min(1),
  reason: z.string().nullable().optional(),
  sessionId: z.string().nullable().optional(),
  runId: z.string().nullable().optional(),
  canPause: z.boolean().optional(),
  canResume: z.boolean().optional(),
  parentArchived: z.boolean().optional(),
});
export type WorkTaskSummary = z.infer<typeof WorkTaskSummarySchema>;

export const WorkTasksViewSchema = z.looseObject({
  schema: z.literal(WORK_TASKS_SCHEMA),
  sessionId: z.string().min(1),
  projectId: z.string().min(1),
  revision: z.string().min(1),
  tasks: z.array(WorkTaskSummarySchema),
});
export type WorkTasksView = z.infer<typeof WorkTasksViewSchema>;

const FINISHED_WORK_TASK_STATUSES = new Set([
  "done",
  "not_started",
  "completed",
  "cancelled",
  "canceled",
  "rejected",
  "withdrawn",
]);

const OVER_WORK_TASK_REASONS = new Set(["withdrawn", "start_failed", "run_failed", "cancelled"]);

export function isUnfinishedWorkTask(task: Pick<WorkTaskSummary, "status" | "reason">): boolean {
  const status = task.status.trim().toLowerCase();
  if (FINISHED_WORK_TASK_STATUSES.has(status)) return false;
  const reason = task.reason?.trim().toLowerCase();
  if (reason && OVER_WORK_TASK_REASONS.has(reason)) return false;
  return true;
}

export function extractWorkTasksNotStoppedCount(conflictBody: unknown): number | null {
  if (typeof conflictBody !== "object" || conflictBody === null) return null;
  if (!("openCount" in conflictBody)) return null;
  const value = conflictBody.openCount;
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
}
