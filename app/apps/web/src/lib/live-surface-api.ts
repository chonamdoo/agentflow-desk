import {
  type DeleteLiveSurfaceResponse,
  DeleteLiveSurfaceResponse as DeleteLiveSurfaceResponseSchema,
  type LiveSurfaceListResponse,
  LiveSurfaceListResponse as LiveSurfaceListResponseSchema,
  type LiveSurfaceTicketResponse,
  LiveSurfaceTicketResponse as LiveSurfaceTicketResponseSchema,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { classifyPlainForbiddenBody } from "@/lib/api/http";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

const ErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export class LiveSurfaceApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "LiveSurfaceApiError";
  }
}

export function liveSurfacesQueryKey(sessionId: string) {
  return ["live-surfaces", sessionId] as const;
}

interface LiveSurfaceGuard {
  readonly authEpoch: number;
  readonly connectionPeriod: number;
  readonly hostInstanceId: string | null;
}

function captureLiveSurfaceGuard(): LiveSurfaceGuard {
  const conn = useConnectionStore.getState();
  return {
    authEpoch: getComposerDraftAuthEpoch(),
    connectionPeriod: conn.connectionPeriod,
    hostInstanceId: conn.hostInstanceId,
  };
}

async function parseLiveSurfaceResponse<T>(
  res: Response,
  schema: z.ZodType<T>,
  guard: LiveSurfaceGuard,
): Promise<T> {
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  const plainForbiddenClone =
    res.status === 403 && typeof res.clone === "function" ? res.clone() : null;
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const plainForbidden =
      plainForbiddenClone !== null && raw === null
        ? classifyPlainForbiddenBody(await plainForbiddenClone.text().catch(() => ""))
        : undefined;
    const parsedErr = ErrorEnvelopeSchema.safeParse(raw);
    const code =
      plainForbidden?.code ??
      (parsedErr.success && parsedErr.data.error?.code
        ? parsedErr.data.error.code
        : `http_${res.status}`);
    const message =
      plainForbidden?.message ??
      (parsedErr.success && parsedErr.data.error?.message
        ? parsedErr.data.error.message
        : `Request failed with HTTP ${res.status}`);
    if (res.status === 403 && code === "forbidden_host") {
      const current = useConnectionStore.getState();
      if (
        getComposerDraftAuthEpoch() === guard.authEpoch &&
        current.connectionPeriod === guard.connectionPeriod &&
        current.hostInstanceId === guard.hostInstanceId &&
        current.auth !== "unauthorized"
      ) {
        current.markHostOriginExpired(Date.now());
      }
    }
    explainDeviceRefusal(res, code, message);
    throw new LiveSurfaceApiError(res.status, code, message);
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new LiveSurfaceApiError(
      res.status,
      "invalid_response",
      "Invalid live-surface server payload",
    );
  }
  return parsed.data;
}

export async function listLiveSurfaces(sessionId: string): Promise<LiveSurfaceListResponse> {
  const guard = captureLiveSurfaceGuard();
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
    { credentials: "include" },
  );
  return parseLiveSurfaceResponse(res, LiveSurfaceListResponseSchema, guard);
}

export async function issueLiveSurfaceTicket(
  surfaceId: string,
): Promise<LiveSurfaceTicketResponse> {
  const guard = captureLiveSurfaceGuard();
  const res = await fetch(
    `${serverOrigin}/api/live-surfaces/${encodeURIComponent(surfaceId)}/ticket`,
    {
      method: "POST",
      credentials: "include",
    },
  );
  return parseLiveSurfaceResponse(res, LiveSurfaceTicketResponseSchema, guard);
}

export async function deleteLiveSurface(surfaceId: string): Promise<DeleteLiveSurfaceResponse> {
  const guard = captureLiveSurfaceGuard();
  const res = await fetch(`${serverOrigin}/api/live-surfaces/${encodeURIComponent(surfaceId)}`, {
    method: "DELETE",
    credentials: "include",
  });
  return parseLiveSurfaceResponse(res, DeleteLiveSurfaceResponseSchema, guard);
}

export function buildLiveSurfaceWsUrl(
  ticketResponse: LiveSurfaceTicketResponse,
  origin: string = serverOrigin,
): string {
  const base = (
    origin || (typeof window !== "undefined" ? window.location.origin : "http://localhost")
  ).replace(/\/+$/, "");
  const wsBase = base.replace(/^http:/i, "ws:").replace(/^https:/i, "wss:");
  const parsed = new URL(ticketResponse.wsPath, base);
  if (!parsed.searchParams.has("surfaceId")) {
    parsed.searchParams.set("surfaceId", ticketResponse.surfaceId);
  }
  parsed.searchParams.set("ticket", ticketResponse.ticket);
  return `${wsBase}${parsed.pathname}${parsed.search}`;
}
