import {
  type SessionWorkItem,
  type SessionWorkItemHistoryEntry,
  type SessionWorkItemHistoryResponse,
  SessionWorkItemHistoryResponse as SessionWorkItemHistoryResponseSchema,
  type SessionWorkItemMutationResponse,
  SessionWorkItemMutationResponse as SessionWorkItemMutationResponseSchema,
  type SessionWorkItemStatus,
  type SessionWorkItemsListResponse,
  SessionWorkItemsListResponse as SessionWorkItemsListResponseSchema,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { translate } from "@/lib/i18n";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export type {
  SessionWorkItem,
  SessionWorkItemHistoryEntry,
  SessionWorkItemHistoryResponse,
  SessionWorkItemMutationResponse,
  SessionWorkItemStatus,
  SessionWorkItemsListResponse,
};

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

export function createWorkItemIdempotencyKey(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `web-create-${crypto.randomUUID()}`;
  }
  return `web-create-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}

export function formatWorkItemError(
  error: unknown,
  isKo: boolean,
): {
  status: number;
  code: string;
  message: string;
} {
  const lang = isKo ? "ko" : "en";
  if (error instanceof WorkItemApiError) {
    if (error.status === 403 || error.code === "forbidden") {
      return {
        status: error.status,
        code: error.code,
        message: translate(lang, "workItems.error.readOnly"),
      };
    }
    if (
      (error.status === 400 || error.status === 409) &&
      (error.code === "work_item_limit_exceeded" || error.code === "too_many_work_items")
    ) {
      return {
        status: error.status,
        code: error.code,
        message: translate(lang, "workItems.error.limitExceeded", { code: error.code }),
      };
    }
    if (error.status === 409) {
      if (error.code === "work_item_revision_conflict") {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.revisionConflict", { code: error.code }),
        };
      }
      if (error.code === "work_item_human_protected") {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.humanProtected", { code: error.code }),
        };
      }
      if (error.code === "work_item_terminal_locked") {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.terminalLocked", { code: error.code }),
        };
      }
      if (
        error.code === "work_item_idempotency_mismatch" ||
        error.code === "work_item_idempotency_conflict"
      ) {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.idempotencyMismatch", { code: error.code }),
        };
      }
      if (
        error.code === "work_item_dependency_incomplete" ||
        error.code === "work_item_unmet_dependencies"
      ) {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.unmetDependencies", { code: error.code }),
        };
      }
      if (error.code === "work_item_terminal_revival_blocked") {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.terminalRevivalBlocked", { code: error.code }),
        };
      }
      if (error.code.includes("duplicate")) {
        return {
          status: error.status,
          code: error.code,
          message: translate(lang, "workItems.error.duplicate", { code: error.code }),
        };
      }
      return {
        status: error.status,
        code: error.code,
        message: translate(lang, "workItems.error.conflictOther", { code: error.code }),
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
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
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
    explainDeviceRefusal(res, code, message);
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
