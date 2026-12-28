import {
  type LiveSurfaceListResponse,
  LiveSurfaceListResponse as LiveSurfaceListResponseSchema,
  type LiveSurfaceTicketResponse,
  LiveSurfaceTicketResponse as LiveSurfaceTicketResponseSchema,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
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

async function parseLiveSurfaceResponse<T>(res: Response, schema: z.ZodType<T>): Promise<T> {
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const parsedErr = ErrorEnvelopeSchema.safeParse(raw);
    const code =
      parsedErr.success && parsedErr.data.error?.code
        ? parsedErr.data.error.code
        : `http_${res.status}`;
    const message =
      parsedErr.success && parsedErr.data.error?.message
        ? parsedErr.data.error.message
        : `Request failed with HTTP ${res.status}`;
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
  const res = await fetch(
    `${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
    { credentials: "include" },
  );
  return parseLiveSurfaceResponse(res, LiveSurfaceListResponseSchema);
}

const DeleteLiveSurfaceResponseSchema = z.object({
  deleted: z.boolean(),
  surfaceId: z.string(),
});

export async function issueLiveSurfaceTicket(
  surfaceId: string,
): Promise<LiveSurfaceTicketResponse> {
  const res = await fetch(
    `${serverOrigin}/api/live-surfaces/${encodeURIComponent(surfaceId)}/ticket`,
    {
      method: "POST",
      credentials: "include",
    },
  );
  return parseLiveSurfaceResponse(res, LiveSurfaceTicketResponseSchema);
}

export async function deleteLiveSurface(
  surfaceId: string,
): Promise<{ deleted: boolean; surfaceId: string }> {
  const res = await fetch(`${serverOrigin}/api/live-surfaces/${encodeURIComponent(surfaceId)}`, {
    method: "DELETE",
    credentials: "include",
  });
  return parseLiveSurfaceResponse(res, DeleteLiveSurfaceResponseSchema);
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
