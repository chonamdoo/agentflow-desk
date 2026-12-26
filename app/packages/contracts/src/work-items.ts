import { z } from "zod";
import { Id } from "./common";
import { WorkItemActor } from "./session-todos";

export const SessionWorkItemStatus = z.enum([
  "open",
  "in_progress",
  "blocked",
  "verified_done",
  "dropped_by_user",
]);
export type SessionWorkItemStatus = z.infer<typeof SessionWorkItemStatus>;

export const SessionWorkItemDoneReport = z.object({
  evidence: z.string(),
  reportedAt: z.string(),
});
export type SessionWorkItemDoneReport = z.infer<typeof SessionWorkItemDoneReport>;

export const SessionWorkItem = z.object({
  id: z.string(),
  sessionId: z.string(),
  projectId: z.string().nullable(),
  originTurnSeq: z.number(),
  title: z.string(),
  assignee: z.string().nullable(),
  dependsOn: z.array(z.string()).default([]),
  verbatimConstraint: z.string().nullable(),
  status: SessionWorkItemStatus,
  evidenceRef: z.string().nullable(),
  doneReport: SessionWorkItemDoneReport.nullable().optional(),
  revision: z.number(),
  pinned: z.boolean().optional(),
  humanProtected: z.boolean().optional(),
  lastEditor: WorkItemActor.optional().catch(undefined),
  createdAt: z.string(),
  updatedAt: z.string(),
});
export type SessionWorkItem = z.infer<typeof SessionWorkItem>;

export const SessionWorkItemsListResponse = z.object({
  sessionId: z.string(),
  workItems: z.array(SessionWorkItem),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemsListResponse = z.infer<typeof SessionWorkItemsListResponse>;

export const SessionWorkItemMutationResponse = z.object({
  sessionId: z.string(),
  workItem: SessionWorkItem,
  workItems: z.array(SessionWorkItem),
  seq: z.number(),
  deduplicated: z.boolean(),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemMutationResponse = z.infer<typeof SessionWorkItemMutationResponse>;

export const SessionWorkItemHistoryEntry = z.object({
  id: z.number(),
  sessionId: z.string(),
  workItemId: z.string(),
  revision: z.number(),
  action: z.string(),
  actor: z.string(),
  fromStatus: z.string().nullable(),
  toStatus: z.string(),
  title: z.string(),
  assignee: z.string().nullable(),
  dependsOn: z.array(z.string()).default([]),
  verbatimConstraint: z.string().nullable(),
  evidenceRef: z.string().nullable(),
  idempotencyKey: z.string().nullable(),
  createdAt: z.string(),
});
export type SessionWorkItemHistoryEntry = z.infer<typeof SessionWorkItemHistoryEntry>;

export const SessionWorkItemHistoryResponse = z.object({
  sessionId: z.string(),
  history: z.array(SessionWorkItemHistoryEntry),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemHistoryResponse = z.infer<typeof SessionWorkItemHistoryResponse>;

export const SessionWorkItemsUpdatedPayload = z.object({
  sessionId: Id,
  workItem: SessionWorkItem,
  action: z.enum(["created", "updated", "transitioned"]),
});
export type SessionWorkItemsUpdatedPayload = z.infer<typeof SessionWorkItemsUpdatedPayload>;
