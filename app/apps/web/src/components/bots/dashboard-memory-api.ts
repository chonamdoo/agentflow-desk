import type { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import {
  type BotDashboard,
  type BotDashboardConfirmRequest,
  BotDashboardConfirmRequestSchema,
  type BotDashboardConfirmResponse,
  BotDashboardConfirmResponseSchema,
  type BotDashboardDecision,
  type BotDashboardDecisionsRequest,
  BotDashboardDecisionsRequestSchema,
  type BotDashboardDecisionsResponse,
  BotDashboardDecisionsResponseSchema,
  BotDashboardDeleteResponseSchema,
  type BotDashboardDiagnostics,
  BotDashboardDiagnosticsSchema,
  type BotDashboardMetricsRequest,
  BotDashboardMetricsRequestSchema,
  type BotDashboardMetricsResponse,
  BotDashboardMetricsResponseSchema,
  type BotDashboardPreviewRequest,
  BotDashboardPreviewRequestSchema,
  type BotDashboardPreviewResponse,
  BotDashboardPreviewResponseSchema,
  BotDashboardRestoreResponseSchema,
  BotDashboardRevokeResponseSchema,
  BotDashboardSchema,
  type BotDashboardStarterDraftRequest,
  BotDashboardStarterDraftRequestSchema,
  type BotDashboardStarterDraftResponse,
  BotDashboardStarterDraftResponseSchema,
  type BotMemoryExpireResponse,
  BotMemoryExpireResponseSchema,
  type BotMemoryForgetResponse,
  BotMemoryForgetResponseSchema,
  type BotMemoryList,
  BotMemoryListSchema,
  type BotMemoryPack,
  BotMemoryPackSchema,
  BotMemoryProposeResponseSchema,
  type BotMemoryReceipt,
  BotMemoryReceiptSchema,
} from "./dashboard-memory-schemas";

const DECISION_LIMIT = 64;

export class BotDashboardMemoryError extends Error {
  readonly status: number;
  readonly code: string;
  readonly isRevoked: boolean;
  readonly isConflict: boolean;
  readonly isCapabilityUnavailable: boolean;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "BotDashboardMemoryError";
    this.status = status;
    this.code = code;
    this.isRevoked = status === 410 && code === "dashboard_revoked";
    this.isConflict =
      status === 409 && (code === "memory_revision_conflict" || code === "body_hash_mismatch");
    this.isCapabilityUnavailable =
      (status === 501 || status === 503) && code === "capability_unavailable";
  }
}

function botPath(botId: string, tail: string): string {
  return `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/${tail}`;
}

async function requestJson<T>(
  url: string,
  schema: z.ZodType<T>,
  opts: { method?: string; body?: unknown; signal?: AbortSignal } = {},
): Promise<T> {
  const response = await fetch(url, {
    method: opts.method ?? "GET",
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    signal: opts.signal,
    ...(opts.body !== undefined
      ? { headers: { "content-type": "application/json" }, body: JSON.stringify(opts.body) }
      : {}),
  });
  const payload = await response.json().catch(() => null);
  opts.signal?.throwIfAborted();
  if (!response.ok) {
    const errObj =
      payload && typeof payload === "object" && "error" in payload
        ? (payload.error as { code?: string; message?: string } | null)
        : null;
    const code =
      typeof errObj?.code === "string" && errObj.code.length > 0
        ? errObj.code
        : `http_${response.status}`;
    const rawMessage =
      typeof errObj?.message === "string" && errObj.message.length > 0 ? errObj.message : code;
    const message = explainDeviceRefusal(response, code, errObj?.message) ?? rawMessage;
    throw new BotDashboardMemoryError(response.status, code, message);
  }
  return schema.parse(payload);
}

export function fetchBotDashboard(botId: string, signal?: AbortSignal): Promise<BotDashboard> {
  return requestJson(botPath(botId, "dashboard"), BotDashboardSchema, { signal });
}

export function applyBotDashboardStarterDraft(
  botId: string,
  req: BotDashboardStarterDraftRequest,
  signal?: AbortSignal,
): Promise<BotDashboardStarterDraftResponse> {
  const validated = BotDashboardStarterDraftRequestSchema.parse(req);
  return requestJson(
    botPath(botId, "dashboard/starter-draft"),
    BotDashboardStarterDraftResponseSchema,
    { method: "POST", body: validated, signal },
  );
}

export function previewBotDashboard(
  botId: string,
  req: BotDashboardPreviewRequest,
  signal?: AbortSignal,
): Promise<BotDashboardPreviewResponse> {
  const validated = BotDashboardPreviewRequestSchema.parse(req);
  return requestJson(botPath(botId, "dashboard/preview"), BotDashboardPreviewResponseSchema, {
    method: "POST",
    body: validated,
    signal,
  });
}

export function confirmBotDashboard(
  botId: string,
  req: BotDashboardConfirmRequest,
  signal?: AbortSignal,
): Promise<BotDashboardConfirmResponse> {
  const validated = BotDashboardConfirmRequestSchema.parse(req);
  return requestJson(botPath(botId, "dashboard/confirm"), BotDashboardConfirmResponseSchema, {
    method: "POST",
    body: validated,
    signal,
  });
}

export function recordBotDashboardMetrics(
  botId: string,
  req: BotDashboardMetricsRequest,
  signal?: AbortSignal,
): Promise<BotDashboardMetricsResponse> {
  const validated = BotDashboardMetricsRequestSchema.parse(req);
  return requestJson(botPath(botId, "dashboard/metrics"), BotDashboardMetricsResponseSchema, {
    method: "POST",
    body: validated,
    signal,
  });
}

export function upsertBotDashboardDecisions(
  botId: string,
  req: BotDashboardDecisionsRequest,
  signal?: AbortSignal,
): Promise<BotDashboardDecisionsResponse> {
  const validated = BotDashboardDecisionsRequestSchema.parse(req);
  return requestJson(botPath(botId, "dashboard/decisions"), BotDashboardDecisionsResponseSchema, {
    method: "POST",
    body: validated,
    signal,
  });
}

const DECISION_ADD_MAX_ATTEMPTS = 3;

export async function addBotDashboardDecision(
  botId: string,
  decision: { title: string; reason?: string | undefined },
): Promise<BotDashboardDecisionsResponse> {
  const newItem = { ...decision, itemId: crypto.randomUUID(), status: "open" as const };
  for (let attempt = 1; ; attempt += 1) {
    const latest = await fetchBotDashboard(botId);
    const saved = latest.state === "deleted" ? [] : latest.decisionItems;
    if (saved.length >= DECISION_LIMIT) {
      throw new BotDashboardMemoryError(400, "decision_limit", "Decision limit reached");
    }
    try {
      return await upsertBotDashboardDecisions(botId, {
        decisionItems: [...saved.map(({ updatedAt: _updatedAt, ...item }) => item), newItem],
        ...(latest.decisionsVersion !== undefined
          ? { expectedDecisionsVersion: latest.decisionsVersion }
          : {}),
      });
    } catch (error) {
      const isDecisionsConflict =
        error instanceof BotDashboardMemoryError &&
        error.status === 409 &&
        error.code === "dashboard_decisions_conflict";
      if (!isDecisionsConflict || attempt >= DECISION_ADD_MAX_ATTEMPTS) {
        throw error;
      }
    }
  }
}

export type BotDashboardDecisionBlockReason =
  | "deleted"
  | "missing"
  | "ambiguous"
  | "status_changed"
  | "content_changed";

export type ConfirmBotDashboardDecisionResult =
  | {
      readonly status: "confirmed";
      readonly response: BotDashboardDecisionsResponse;
    }
  | {
      readonly status: "blocked";
      readonly reason: BotDashboardDecisionBlockReason;
      readonly latest: BotDashboard;
    };

function sameEvidenceLinks(
  left: BotDashboardDecision["evidenceLinks"],
  right: BotDashboardDecision["evidenceLinks"],
): boolean {
  if (left.length !== right.length) return false;
  return left.every((link, index) => {
    const other = right[index];
    return (
      other !== undefined &&
      link.kind === other.kind &&
      link.targetId === other.targetId &&
      link.label === other.label &&
      link.verified === other.verified
    );
  });
}

function hasSameDecisionContent(left: BotDashboardDecision, right: BotDashboardDecision): boolean {
  return (
    left.itemId === right.itemId &&
    left.title === right.title &&
    left.reason === right.reason &&
    sameEvidenceLinks(left.evidenceLinks, right.evidenceLinks)
  );
}

function classifyDecisionBlockReason(
  shown: BotDashboardDecision,
  latest: readonly BotDashboardDecision[],
  matchCount: number,
): BotDashboardDecisionBlockReason {
  const sameId = latest.filter((item) => item.itemId === shown.itemId);
  if (sameId.length === 0) return "missing";
  if (shown.status === "open" && matchCount > 1) return "ambiguous";
  if (
    sameId.some((item) => hasSameDecisionContent(item, shown)) ||
    sameId.every((item) => item.status !== shown.status)
  ) {
    return "status_changed";
  }
  return "content_changed";
}

export async function confirmBotDashboardDecision(
  botId: string,
  shown: BotDashboardDecision,
): Promise<ConfirmBotDashboardDecisionResult> {
  const latest = await fetchBotDashboard(botId);
  if (latest.state === "deleted") {
    return { status: "blocked", reason: "deleted", latest };
  }
  const items = latest.decisionItems;
  const matches = items.reduce<number[]>((acc, item, index) => {
    if (item.status === shown.status && hasSameDecisionContent(item, shown)) {
      acc.push(index);
    }
    return acc;
  }, []);
  const position = matches.length === 1 ? matches[0] : undefined;
  if (position === undefined || shown.status !== "open") {
    return {
      status: "blocked",
      reason: classifyDecisionBlockReason(shown, items, matches.length),
      latest,
    };
  }
  const response = await upsertBotDashboardDecisions(botId, {
    decisionItems: items.map(({ updatedAt: _updatedAt, ...item }, index) =>
      index === position ? { ...item, status: "resolved" as const } : item,
    ),
    ...(latest.decisionsVersion !== undefined
      ? { expectedDecisionsVersion: latest.decisionsVersion }
      : {}),
  });
  return { status: "confirmed", response };
}

export function deleteBotDashboard(botId: string, signal?: AbortSignal) {
  return requestJson(botPath(botId, "dashboard/delete"), BotDashboardDeleteResponseSchema, {
    method: "POST",
    body: {},
    signal,
  });
}

export function deleteBotDashboardResource(botId: string, signal?: AbortSignal) {
  return requestJson(botPath(botId, "dashboard"), BotDashboardDeleteResponseSchema, {
    method: "DELETE",
    signal,
  });
}

export function restoreBotDashboard(botId: string, signal?: AbortSignal) {
  return requestJson(botPath(botId, "dashboard/restore"), BotDashboardRestoreResponseSchema, {
    method: "POST",
    body: {},
    signal,
  });
}

export function revokeBotDashboard(botId: string, signal?: AbortSignal) {
  return requestJson(botPath(botId, "dashboard/revoke"), BotDashboardRevokeResponseSchema, {
    method: "POST",
    body: {},
    signal,
  });
}

export function fetchBotDashboardDiagnostics(
  botId: string,
  signal?: AbortSignal,
): Promise<BotDashboardDiagnostics> {
  return requestJson(botPath(botId, "dashboard/diagnostics"), BotDashboardDiagnosticsSchema, {
    signal,
  });
}

export function listBotMemory(
  botId: string,
  opts: { includeInactive?: boolean } = {},
  signal?: AbortSignal,
): Promise<BotMemoryList> {
  const qs = opts.includeInactive ? "?includeInactive=true" : "";
  return requestJson(botPath(botId, `memory${qs}`), BotMemoryListSchema, { signal });
}

export function fetchBotMemoryPack(
  botId: string,
  opts: { tokenCap?: number; scopeRef?: string } = {},
  signal?: AbortSignal,
): Promise<BotMemoryPack> {
  const params = new URLSearchParams();
  if (typeof opts.tokenCap === "number" && Number.isInteger(opts.tokenCap) && opts.tokenCap > 0) {
    params.set("tokenCap", String(opts.tokenCap));
  }
  if (opts.scopeRef && opts.scopeRef.trim().length > 0) {
    params.set("scopeRef", opts.scopeRef.trim());
  }
  const qs = params.size > 0 ? `?${params.toString()}` : "";
  return requestJson(botPath(botId, `memory/pack${qs}`), BotMemoryPackSchema, { signal });
}

export interface CreateBotMemoryNoteInput {
  noteId?: string;
  title: string;
  body: string;
  pinned: boolean;
  priority: number;
  expiresAt?: number | null;
  sourceRef?: string | null;
  scopeRef?: string | null;
}

export function createBotMemoryNote(
  botId: string,
  input: CreateBotMemoryNoteInput,
  signal?: AbortSignal,
): Promise<BotMemoryReceipt> {
  return requestJson(botPath(botId, "memory"), BotMemoryReceiptSchema, {
    method: "POST",
    body: input,
    signal,
  });
}

export interface ProposeBotMemoryNoteInput {
  noteId?: string;
  sourceRunId: string;
  title: string;
  body: string;
  sourceTaint?: number;
  sourceRef?: string | null;
  scopeRef?: string | null;
}

export function proposeBotMemoryNote(
  botId: string,
  input: ProposeBotMemoryNoteInput,
  signal?: AbortSignal,
) {
  return requestJson(botPath(botId, "memory/propose"), BotMemoryProposeResponseSchema, {
    method: "POST",
    body: input,
    signal,
  });
}

export interface UpdateBotMemoryNoteInput {
  expectedRev: number;
  title: string;
  body: string;
  pinned: boolean;
  priority: number;
  expiresAt?: number | null;
  sourceRef?: string | null;
  scopeRef?: string | null;
}

export function updateBotMemoryNote(
  botId: string,
  noteId: string,
  input: UpdateBotMemoryNoteInput,
  signal?: AbortSignal,
): Promise<BotMemoryReceipt> {
  return requestJson(
    botPath(botId, `memory/${encodeURIComponent(noteId)}`),
    BotMemoryReceiptSchema,
    {
      method: "PATCH",
      body: input,
      signal,
    },
  );
}

export interface ApproveBotMemoryNoteInput {
  expectedRev: number;
  expectedBodySha256: string;
  editedTitle?: string;
  editedBody?: string;
  pinned: boolean;
  priority: number;
  scopeRef?: string | null;
}

export function approveBotMemoryNote(
  botId: string,
  noteId: string,
  input: ApproveBotMemoryNoteInput,
  signal?: AbortSignal,
): Promise<BotMemoryReceipt> {
  return requestJson(
    botPath(botId, `memory/${encodeURIComponent(noteId)}/approve`),
    BotMemoryReceiptSchema,
    {
      method: "POST",
      body: input,
      signal,
    },
  );
}

export function forgetBotMemoryNote(
  botId: string,
  noteId: string,
  expectedRev: number,
  signal?: AbortSignal,
): Promise<BotMemoryForgetResponse> {
  return requestJson(
    botPath(botId, `memory/${encodeURIComponent(noteId)}?expectedRev=${expectedRev}`),
    BotMemoryForgetResponseSchema,
    {
      method: "DELETE",
      signal,
    },
  );
}

export function expireBotMemoryNotes(
  botId: string,
  opts: { nowMs?: number } = {},
  signal?: AbortSignal,
): Promise<BotMemoryExpireResponse> {
  return requestJson(botPath(botId, "memory/expire"), BotMemoryExpireResponseSchema, {
    method: "POST",
    body: opts.nowMs !== undefined ? { nowMs: opts.nowMs } : {},
    signal,
  });
}
