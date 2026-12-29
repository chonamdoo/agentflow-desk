import { z } from "zod";
import { Id } from "./common";

export const SessionFlowStepStatusSchema = z.enum([
  "done",
  "active",
  "waiting_human",
  "failed",
  "pending",
]);
export type SessionFlowStepStatus = z.infer<typeof SessionFlowStepStatusSchema>;

export const SessionFlowOwnerKindSchema = z.enum(["provider", "human", "bot"]);
export type SessionFlowOwnerKind = z.infer<typeof SessionFlowOwnerKindSchema>;

export const SessionFlowStepSchema = z.object({
  id: z.string().min(1),
  label: z.string().min(1),
  status: SessionFlowStepStatusSchema,
  ownerKind: SessionFlowOwnerKindSchema,
  ownerName: z.string().min(1),
  providerId: z.string().nullable().optional(),
});
export type SessionFlowStep = z.infer<typeof SessionFlowStepSchema>;

export const SessionFlowSchema = z.object({
  sessionId: Id,
  editable: z.boolean(),
  steps: z.array(SessionFlowStepSchema),
});
export type SessionFlow = z.infer<typeof SessionFlowSchema>;
export type SessionFlowResponse = SessionFlow;

export const PatchSessionFlowRequestSchema = z.object({
  steps: z.array(SessionFlowStepSchema),
});
export type PatchSessionFlowRequest = z.infer<typeof PatchSessionFlowRequestSchema>;

export const SessionFlowUpdatedPayload = z.object({
  sessionId: Id.optional(),
});
export type SessionFlowUpdatedPayload = z.infer<typeof SessionFlowUpdatedPayload>;
