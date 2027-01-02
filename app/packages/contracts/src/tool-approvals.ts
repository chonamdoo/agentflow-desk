import { z } from "zod";
import { Id, Timestamp } from "./common";

export const ToolApprovalRiskLevelSchema = z.enum(["low", "medium", "high", "critical"]);
export type ToolApprovalRiskLevel = z.infer<typeof ToolApprovalRiskLevelSchema>;

export const ToolApprovalStatusSchema = z.enum([
  "pending",
  "approved",
  "denied",
  "expired",
  "consumed",
]);
export type ToolApprovalStatus = z.infer<typeof ToolApprovalStatusSchema>;

export const ToolApprovalDecisionSchema = z.enum(["approve", "deny"]);
export type ToolApprovalDecision = z.infer<typeof ToolApprovalDecisionSchema>;

export const ToolApprovalTargetCellSchema = z.discriminatedUnion("status", [
  z.object({ status: z.literal("read"), cellType: z.string(), source: z.string() }),
  z.object({
    status: z.literal("unavailable"),
    reason: z
      .enum(["outside_workspace", "file_unreadable", "cell_not_found", "cell_too_large"])
      .catch("file_unreadable"),
  }),
]);
export type ToolApprovalTargetCell = z.infer<typeof ToolApprovalTargetCellSchema>;

export const ToolApprovalKindSchema = z
  .enum(["edit", "delete", "move", "execute", "read", "search", "fetch", "think", "other"])
  .catch("other");
export type ToolApprovalKind = z.infer<typeof ToolApprovalKindSchema>;

export const SessionToolApprovalRecordSchema = z.object({
  approvalId: Id,
  sessionId: Id,
  projectId: z.string().min(1).optional(),
  executionCwd: z.string().min(1).optional(),
  notice: z.string().min(1).optional(),
  turnId: z.string().min(1),
  provider: z.string().min(1),
  requestId: z.string().min(1),
  toolName: z.string().min(1),
  toolInput: z.unknown(),
  toolKind: ToolApprovalKindSchema.optional(),
  requestText: z.string().optional(),
  targetCell: ToolApprovalTargetCellSchema.optional(),
  riskLevel: ToolApprovalRiskLevelSchema,
  mobileApprovable: z.boolean(),
  securityWarning: z.string().optional(),
  actionHash: z.string().regex(/^[0-9a-f]{64}$/i),
  status: ToolApprovalStatusSchema,
  decision: ToolApprovalDecisionSchema.nullable().optional(),
  decisionReason: z.string().nullable().optional(),
  decidedBy: z.string().nullable().optional(),
  createdAt: Timestamp,
  expiresAt: Timestamp,
  decidedAt: Timestamp.nullable().optional(),
  consumedAt: Timestamp.nullable().optional(),
});
export type SessionToolApprovalRecord = z.infer<typeof SessionToolApprovalRecordSchema>;

export const SessionToolApprovalsListResponseSchema = z.object({
  approvals: z.array(SessionToolApprovalRecordSchema),
  items: z.array(SessionToolApprovalRecordSchema).optional(),
});
export type SessionToolApprovalsListResponse = z.infer<
  typeof SessionToolApprovalsListResponseSchema
>;

export const DecideSessionToolApprovalRequestSchema = z.object({
  decision: ToolApprovalDecisionSchema,
  actionHash: z.string().regex(/^[0-9a-f]{64}$/i),
  reason: z.string().min(1).optional(),
});
export type DecideSessionToolApprovalRequest = z.infer<
  typeof DecideSessionToolApprovalRequestSchema
>;

export const DecideSessionToolApprovalResponseSchema = z.object({
  approval: SessionToolApprovalRecordSchema,
});
export type DecideSessionToolApprovalResponse = z.infer<
  typeof DecideSessionToolApprovalResponseSchema
>;

export const SessionToolApprovalRequestedPayload = z.object({
  approvalId: Id,
  sessionId: Id,
  turnId: z.string().min(1),
  provider: z.string().min(1),
  requestId: z.string().min(1),
  toolName: z.string().min(1),
  toolInput: z.unknown().optional(),
  riskLevel: ToolApprovalRiskLevelSchema,
  mobileApprovable: z.boolean(),
  securityWarning: z.string().optional(),
  actionHash: z.string().regex(/^[0-9a-f]{64}$/i),
  status: ToolApprovalStatusSchema,
  createdAt: Timestamp,
  expiresAt: Timestamp,
});
export type SessionToolApprovalRequestedPayload = z.infer<
  typeof SessionToolApprovalRequestedPayload
>;

export const SessionToolApprovalResolvedPayload = z.object({
  approvalId: Id,
  sessionId: Id,
  turnId: z.string().min(1).optional(),
  provider: z.string().min(1).optional(),
  requestId: z.string().min(1).optional(),
  toolName: z.string().min(1).optional(),
  riskLevel: ToolApprovalRiskLevelSchema.optional(),
  mobileApprovable: z.boolean().optional(),
  securityWarning: z.string().optional(),
  actionHash: z
    .string()
    .regex(/^[0-9a-f]{64}$/i)
    .optional(),
  status: ToolApprovalStatusSchema,
  decision: ToolApprovalDecisionSchema.nullable().optional(),
  reason: z.string().nullable().optional(),
  decidedBy: z.string().nullable().optional(),
  decidedAt: Timestamp.nullable().optional(),
});
export type SessionToolApprovalResolvedPayload = z.infer<typeof SessionToolApprovalResolvedPayload>;

export const SessionNeedsInputPayload = z.object({
  sessionId: Id,
  projectId: z.string().nullable().optional(),
  turnId: z.string().min(1).optional(),
  approvalId: Id.optional(),
  toolName: z.string().min(1).optional(),
  riskLevel: ToolApprovalRiskLevelSchema.optional(),
  securityWarning: z.string().optional(),
  dedupKey: z.string().min(1).optional(),
  session: z
    .object({
      id: Id,
      purpose: z.string().optional(),
      workKey: z.string().nullable().optional(),
    })
    .optional(),
});
export type SessionNeedsInputPayload = z.infer<typeof SessionNeedsInputPayload>;
