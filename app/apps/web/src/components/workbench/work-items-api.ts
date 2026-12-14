import { z } from "zod";
import { serverOrigin } from "@/lib/api";

const SessionWorkItemStatusSchema = z.enum([
  "open",
  "in_progress",
  "blocked",
  "verified_done",
  "dropped_by_user",
]);
export type SessionWorkItemStatus = z.infer<typeof SessionWorkItemStatusSchema>;

const SessionWorkItemSchema = z.object({
  id: z.string(),
  sessionId: z.string(),
  projectId: z.string().nullable(),
  originTurnSeq: z.number(),
  title: z.string(),
  assignee: z.string().nullable(),
  dependsOn: z.array(z.string()).default([]),
  verbatimConstraint: z.string().nullable(),
  status: SessionWorkItemStatusSchema,
  evidenceRef: z.string().nullable(),
  revision: z.number(),
  createdAt: z.string(),
  updatedAt: z.string(),
});
export type SessionWorkItem = z.infer<typeof SessionWorkItemSchema>;

const SessionWorkItemsListResponseSchema = z.object({
  sessionId: z.string(),
  workItems: z.array(SessionWorkItemSchema),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemsListResponse = z.infer<typeof SessionWorkItemsListResponseSchema>;

const SessionWorkItemMutationResponseSchema = z.object({
  sessionId: z.string(),
  workItem: SessionWorkItemSchema,
  workItems: z.array(SessionWorkItemSchema),
  seq: z.number(),
  deduplicated: z.boolean(),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemMutationResponse = z.infer<typeof SessionWorkItemMutationResponseSchema>;

const SessionWorkItemHistoryEntrySchema = z.object({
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
export type SessionWorkItemHistoryEntry = z.infer<typeof SessionWorkItemHistoryEntrySchema>;

const SessionWorkItemHistoryResponseSchema = z.object({
  sessionId: z.string(),
  history: z.array(SessionWorkItemHistoryEntrySchema),
  completionAuthority: z.string(),
  isRunDoneTruth: z.literal(false),
});
export type SessionWorkItemHistoryResponse = z.infer<typeof SessionWorkItemHistoryResponseSchema>;

const WorkItemErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export class WorkItemApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "WorkItemApiError";
  }
}

export function sessionWorkItemsKey(sessionId: string) {
  return ["session-work-items", sessionId] as const;
}

export function sessionWorkItemsHistoryKey(sessionId: string) {
  return ["session-work-items-history", sessionId] as const;
}

export function formatWorkItemError(
  error: unknown,
  isKo: boolean,
): {
  status: number;
  code: string;
  message: string;
} {
  if (error instanceof WorkItemApiError) {
    if (error.status === 403 || error.code === "forbidden") {
      return {
        status: error.status,
        code: error.code,
        message: isKo
          ? "읽기 전용 권한에서는 작업 항목을 추가하거나 변경할 수 없습니다."
          : "Read-only permission cannot create or modify work items.",
      };
    }
    if (error.status === 409) {
      if (error.code.includes("duplicate")) {
        return {
          status: error.status,
          code: error.code,
          message: isKo
            ? `중복된 작업 항목 요청이 거절되었습니다 (${error.code}).`
            : `Duplicate work item request rejected (${error.code}).`,
        };
      }
      return {
        status: error.status,
        code: error.code,
        message: isKo
          ? `버전 충돌(409)이 감지되어 최신 목록을 다시 불러왔습니다 (${error.code}).`
          : `Revision conflict (409) detected; list refreshed (${error.code}).`,
      };
    }
    return { status: error.status, code: error.code, message: error.message };
  }
  return {
    status: 0,
    code: "unknown_error",
    message: error instanceof Error ? error.message : String(error),
  };
}

async function parseWorkItemResponse<T>(res: Response, schema: z.ZodType<T>): Promise<T> {
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const parsedErr = WorkItemErrorEnvelopeSchema.safeParse(raw);
    const code =
      parsedErr.success && parsedErr.data.error?.code
        ? parsedErr.data.error.code
        : `http_${res.status}`;
    const message =
      parsedErr.success && parsedErr.data.error?.message
        ? parsedErr.data.error.message
        : `Request failed with HTTP ${res.status}`;
    throw new WorkItemApiError(res.status, code, message);
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new WorkItemApiError(res.status, "invalid_response", "Invalid work-items server payload");
  }
  return parsed.data;
}

export async function listSessionWorkItems(
  sessionId: string,
): Promise<SessionWorkItemsListResponse> {
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/work-items`,
    {
      credentials: "include",
    },
  );
  return parseWorkItemResponse(res, SessionWorkItemsListResponseSchema);
}

export async function listSessionWorkItemHistory(
  sessionId: string,
): Promise<SessionWorkItemHistoryResponse> {
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/work-items/history`,
    { credentials: "include" },
  );
  return parseWorkItemResponse(res, SessionWorkItemHistoryResponseSchema);
}

export async function createSessionWorkItem(
  sessionId: string,
  input: {
    readonly title: string;
    readonly verbatimConstraint?: string;
    readonly assignee?: string;
    readonly idempotencyKey?: string;
  },
): Promise<SessionWorkItemMutationResponse> {
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/work-items`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        title: input.title,
        ...(input.verbatimConstraint ? { verbatimConstraint: input.verbatimConstraint } : {}),
        ...(input.assignee ? { assignee: input.assignee } : {}),
        ...(input.idempotencyKey ? { idempotencyKey: input.idempotencyKey } : {}),
      }),
    },
  );
  return parseWorkItemResponse(res, SessionWorkItemMutationResponseSchema);
}

export async function transitionSessionWorkItem(
  sessionId: string,
  itemId: string,
  input: {
    readonly status: SessionWorkItemStatus;
    readonly expectedRevision: number;
    readonly evidenceRef?: string;
    readonly allowReopen?: boolean;
  },
): Promise<SessionWorkItemMutationResponse> {
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/work-items/${encodeURIComponent(itemId)}`,
    {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        status: input.status,
        expectedRevision: input.expectedRevision,
        ...(input.evidenceRef ? { evidenceRef: input.evidenceRef } : {}),
        ...(input.allowReopen ? { allowReopen: true } : {}),
      }),
    },
  );
  return parseWorkItemResponse(res, SessionWorkItemMutationResponseSchema);
}
