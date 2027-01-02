import type { QueryClient } from "@tanstack/react-query";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export type SessionAgentScope = "active" | "past";

const SessionAgentCountsSchema = z.object({
  running: z.number().int().nonnegative(),
  waiting: z.number().int().nonnegative(),
  blocked: z.number().int().nonnegative(),
  done: z.number().int().nonnegative(),
  failed: z.number().int().nonnegative(),
  cancelled: z.number().int().nonnegative(),
  unconfirmed: z.number().int().nonnegative(),
  active: z.number().int().nonnegative(),
  past: z.number().int().nonnegative(),
  total: z.number().int().nonnegative(),
});
export type SessionAgentCounts = z.infer<typeof SessionAgentCountsSchema>;

const SessionAgentTargetSchema = z.union([
  z.object({
    type: z.literal("session"),
    sessionId: z.string().min(1),
  }),
  z.object({
    type: z.literal("run"),
    runId: z.string().min(1),
  }),
  z.object({
    type: z.literal("task"),
    sessionId: z.string().min(1),
    taskId: z.string().min(1),
  }),
  z.object({
    type: z.literal("teammate"),
    sessionId: z.string().min(1),
    threadId: z.string().min(1),
    turnId: z.string().nullable().optional(),
    itemId: z.string().nullable().optional(),
  }),
  z
    .object({
      type: z.string(),
    })
    .passthrough(),
]);
export type SessionAgentTarget = z.infer<typeof SessionAgentTargetSchema>;

const SessionAgentItemSchema = z.object({
  key: z.string().min(1),
  parentKey: z.string().nullable().optional().default(null),
  kind: z.string().min(1),
  status: z.string().min(1),
  title: z.string(),
  role: z.string().nullable().optional().default(null),
  provider: z.string().nullable().optional().default(null),
  model: z.string().nullable().optional().default(null),
  reason: z.string().nullable().optional().default(null),
  detail: z.string().nullable().optional().default(null),
  attempt: z.number().int().positive().nullable().optional().default(null),
  startedAt: z.string().nullable().optional().default(null),
  endedAt: z.string().nullable().optional().default(null),
  unobserved: z.array(z.string()).optional().default([]),
  target: SessionAgentTargetSchema.nullable().optional().default(null),
  accountLabel: z.string().nullable().optional(),
});
export type SessionAgentItem = z.infer<typeof SessionAgentItemSchema>;

const SessionAgentsResponseSchema = z.object({
  schema: z.string(),
  sessionId: z.string(),
  projectId: z.string().nullable().optional().default(null),
  scope: z.enum(["active", "past"]),
  revision: z.string(),
  observation: z.string(),
  unobserved: z.array(z.string()).optional().default([]),
  counts: SessionAgentCountsSchema.nullable().optional().default(null),
  taskCounts: SessionAgentCountsSchema.nullable().optional().default(null),
  items: z.array(SessionAgentItemSchema).default([]),
  nextCursor: z.string().nullable().optional().default(null),
});
export type SessionAgentsResponse = z.infer<typeof SessionAgentsResponseSchema>;

const ErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export class SessionAgentsApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "SessionAgentsApiError";
  }
}

const observedAgentsState = new Map<string, { readonly gen: number; readonly revision: string }>();

export function sessionAgentsKey(sessionId: string, scope?: SessionAgentScope) {
  return scope
    ? (["session-agents", sessionId, scope] as const)
    : (["session-agents", sessionId] as const);
}

export function clearObservedSessionAgentsRevisions(): void {
  observedAgentsState.clear();
}

export function captureSessionAgentsGeneration(sessionId: string): number {
  return observedAgentsState.get(sessionId)?.gen ?? 0;
}

export function reconcileSessionAgentsRevision(
  queryClient: QueryClient,
  sessionId: string,
  startGen: number,
  receivedRevision: string | null | undefined,
): void {
  const latest = observedAgentsState.get(sessionId);
  if (!latest) return;
  if (latest.gen > startGen && (!receivedRevision || receivedRevision !== latest.revision)) {
    queueMicrotask(() => {
      void queryClient.invalidateQueries({ queryKey: sessionAgentsKey(sessionId) });
    });
  }
}

export async function handleSessionAgentsWsUpdate(
  queryClient: QueryClient,
  sessionId: string,
  revision: string,
): Promise<boolean> {
  const queryKey = sessionAgentsKey(sessionId);
  const queries = queryClient.getQueryCache().findAll({ queryKey });
  const hasFetching = queries.some((q) => q.state.fetchStatus === "fetching");
  const allMatch =
    !hasFetching &&
    queries.length > 0 &&
    queries.every((q) => {
      const data = q.state.data as { readonly revision?: string } | null | undefined;
      return data != null && data.revision === revision;
    });
  if (allMatch) {
    return false;
  }
  const nextGen = (observedAgentsState.get(sessionId)?.gen ?? 0) + 1;
  observedAgentsState.set(sessionId, { gen: nextGen, revision });
  await queryClient.cancelQueries({ queryKey });
  await queryClient.invalidateQueries({ queryKey });
  return true;
}

export function isSessionAgentsUnobserved(
  response: Pick<SessionAgentsResponse, "observation" | "counts">,
): boolean {
  return (
    response.observation === "unsupported" ||
    response.observation === "unobservable" ||
    response.counts === null
  );
}

export async function fetchSessionAgents(
  sessionId: string,
  opts: {
    readonly scope?: SessionAgentScope;
    readonly limit?: number;
    readonly cursor?: string | null;
  } = {},
  origin: string = serverOrigin,
  signal?: AbortSignal,
): Promise<SessionAgentsResponse | null> {
  const params = new URLSearchParams();
  params.set("scope", opts.scope ?? "active");
  if (opts.limit !== undefined) {
    params.set("limit", String(Math.max(1, Math.min(100, Math.floor(opts.limit)))));
  }
  if (opts.cursor) {
    params.set("cursor", opts.cursor);
  }
  const res = await fetch(
    `${origin}/api/sessions/${encodeURIComponent(sessionId)}/agents?${params.toString()}`,
    {
      credentials: "include",
      signal,
      cache: "no-store",
    },
  );
  if (res.status === 401 && !signal?.aborted) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  if (!res.ok) {
    const raw: unknown = await res.json().catch(() => null);
    const parsed = ErrorEnvelopeSchema.safeParse(raw);
    const code =
      parsed.success && parsed.data.error?.code ? parsed.data.error.code : `http_${res.status}`;
    const message =
      parsed.success && parsed.data.error?.message
        ? parsed.data.error.message
        : `Request failed with HTTP ${res.status}`;
    if (code === "capability_unavailable") {
      return null;
    }
    explainDeviceRefusal(res, code, message);
    throw new SessionAgentsApiError(res.status, code, message);
  }
  const raw: unknown = await res.json();
  return SessionAgentsResponseSchema.parse(raw);
}
