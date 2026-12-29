import {
  Artifact,
  type PatchSessionFlowRequest,
  PatchSessionFlowRequestSchema,
  type SessionFlow,
  type SessionFlowOwnerKind,
  SessionFlowOwnerKindSchema,
  type SessionFlowResponse,
  SessionFlowSchema,
  type SessionFlowStep,
  SessionFlowStepSchema,
  type SessionFlowStepStatus,
  SessionFlowStepStatusSchema,
} from "@codeden/contracts";
import { z } from "zod";
import type { NaraFlowStepState } from "@/components/nara";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export {
  type PatchSessionFlowRequest,
  PatchSessionFlowRequestSchema,
  type SessionFlow,
  type SessionFlowOwnerKind,
  SessionFlowOwnerKindSchema,
  type SessionFlowResponse,
  SessionFlowSchema,
  type SessionFlowStep,
  SessionFlowStepSchema,
  type SessionFlowStepStatus,
  SessionFlowStepStatusSchema,
};

const SessionArtifactsSchema = z.array(Artifact);

const ErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

class OverviewApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "OverviewApiError";
  }
}

export function sessionFlowKey(sessionId: string) {
  return ["session-flow", sessionId] as const;
}

export function sessionArtifactsKey(sessionId: string) {
  return ["session-artifacts", sessionId] as const;
}

export function mapFlowStatusToState(status: SessionFlowStepStatus): NaraFlowStepState {
  switch (status) {
    case "done":
      return "ok";
    case "active":
      return "now";
    case "waiting_human":
      return "mine";
    case "failed":
      return "bad";
    case "pending":
      return "pending";
  }
}

export function isDefaultHumanFlowName(ownerName: string): boolean {
  const normalized = ownerName.trim().toLowerCase();
  return (
    normalized === "나" ||
    normalized === "me" ||
    normalized === "owner" ||
    normalized === "human" ||
    normalized === "user"
  );
}

async function readErrorEnvelope(res: Response): Promise<OverviewApiError> {
  const raw: unknown = await res.json().catch(() => null);
  const parsed = ErrorEnvelopeSchema.safeParse(raw);
  const code =
    parsed.success && parsed.data.error?.code ? parsed.data.error.code : `http_${res.status}`;
  const message =
    parsed.success && parsed.data.error?.message
      ? parsed.data.error.message
      : `Request failed with HTTP ${res.status}`;
  explainDeviceRefusal(res, code, message);
  return new OverviewApiError(res.status, code, message);
}

export async function getSessionFlow(
  sessionId: string,
  origin: string = serverOrigin,
): Promise<SessionFlowResponse | null> {
  const res = await fetch(`${origin}/api/sessions/${encodeURIComponent(sessionId)}/flow`, {
    credentials: "include",
  });
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
    throw await readErrorEnvelope(res);
  }
  if (res.status === 404 || res.status === 405 || res.status === 204) {
    return null;
  }
  if (!res.ok) {
    throw await readErrorEnvelope(res);
  }
  const raw: unknown = await res.json().catch(() => null);
  if (raw === null) return null;
  const parsed = SessionFlowSchema.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

export async function updateSessionFlow(
  sessionId: string,
  steps: readonly SessionFlowStep[],
  origin: string = serverOrigin,
): Promise<SessionFlowResponse> {
  const body = PatchSessionFlowRequestSchema.parse({ steps });
  const res = await fetch(`${origin}/api/sessions/${encodeURIComponent(sessionId)}/flow`, {
    method: "PATCH",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  if (!res.ok) {
    throw await readErrorEnvelope(res);
  }
  const raw: unknown = await res.json().catch(() => null);
  const parsed = SessionFlowSchema.safeParse(raw);
  if (!parsed.success) {
    throw new OverviewApiError(res.status, "invalid_response", "Invalid session flow payload");
  }
  return parsed.data;
}

export async function listSessionArtifacts(
  sessionId: string,
  origin: string = serverOrigin,
  signal?: AbortSignal,
): Promise<Artifact[]> {
  const params = new URLSearchParams({ sessionId, origin: "turn" });
  const res = await fetch(`${origin}/api/artifacts?${params.toString()}`, {
    credentials: "include",
    signal,
    cache: "no-store",
  });
  if (res.status === 401 && !signal?.aborted) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  if (!res.ok) {
    throw await readErrorEnvelope(res);
  }
  const raw: unknown = await res.json().catch(() => null);
  const parsed = SessionArtifactsSchema.safeParse(raw);
  if (!parsed.success) {
    throw new OverviewApiError(res.status, "invalid_response", "Invalid artifacts server payload");
  }
  return parsed.data;
}
