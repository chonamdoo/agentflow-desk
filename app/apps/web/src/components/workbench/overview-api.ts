import { Artifact } from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const SessionFlowStepStateSchema = z.enum(["pending", "ok", "now", "mine", "bad"]);

const SessionFlowStepSchema = z.object({
  id: z.string().min(1),
  label: z.string().min(1),
  owner: z.string().min(1),
  ownerProvider: z.string().nullable().optional(),
  state: SessionFlowStepStateSchema,
});
export type SessionFlowStep = z.infer<typeof SessionFlowStepSchema>;

const SessionFlowSchema = z.object({
  steps: z.array(SessionFlowStepSchema),
  editable: z.boolean().optional(),
});
export type SessionFlow = z.infer<typeof SessionFlowSchema>;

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

export function isHumanFlowOwner(owner: string): boolean {
  const normalized = owner.trim().toLowerCase();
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
  return new OverviewApiError(res.status, code, message);
}

export async function getSessionFlow(
  sessionId: string,
  origin: string = serverOrigin,
): Promise<SessionFlow | null> {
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
): Promise<SessionFlow> {
  const res = await fetch(`${origin}/api/sessions/${encodeURIComponent(sessionId)}/flow`, {
    method: "PATCH",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ steps }),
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
): Promise<Artifact[]> {
  const params = new URLSearchParams({ sessionId, origin: "turn" });
  const res = await fetch(`${origin}/api/artifacts?${params.toString()}`, {
    credentials: "include",
  });
  if (res.status === 401) {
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
