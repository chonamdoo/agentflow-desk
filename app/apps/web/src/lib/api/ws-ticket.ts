import { z } from "zod";
import type { WsTicketProbeResult } from "./diagnostics-api";
import { ApiRequestError, capabilityDetails, socketUrl } from "./http";

const WsTicketResponseSchema = z.object({
  ticket: z.string().min(1),
  expiresInSec: z.number().int().positive(),
  expiresAt: z.string().refine((value) => Number.isFinite(Date.parse(value)), {
    message: "Invalid expiresAt timestamp",
  }),
});
export type WsTicketResponse = z.infer<typeof WsTicketResponseSchema>;

const RawAuthStatusSchema = z.object({
  mode: z.string().optional(),
  scope: z.string().optional(),
  remote: z.boolean().optional(),
  authenticated: z.boolean().optional(),
  signedIn: z.boolean().optional(),
  networkEnabled: z.boolean().optional(),
  deviceId: z.string().nullable().optional(),
});

export type RealtimeAuthStrategy = "cookie" | "ticket";

export interface RealtimeSessionContext {
  readonly mode?: string;
  readonly remote?: boolean;
  readonly authenticated?: boolean;
  readonly signedIn?: boolean;
  readonly scope?: string;
  readonly deviceId?: string | null;
}

export interface RealtimeAuthenticationDecision {
  readonly strategy: RealtimeAuthStrategy;
  readonly reason: "local_owner_cookie" | "ssh_attach_cookie" | "mobile_remote_ticket";
}

export function resolveRealtimeAuthentication(
  session: RealtimeSessionContext,
): RealtimeAuthenticationDecision {
  if (session.mode === "ssh-attach" || session.scope === "desktop:attach") {
    return { strategy: "cookie", reason: "ssh_attach_cookie" };
  }
  const isRemote =
    session.remote === true ||
    session.mode === "tailscale" ||
    (session.mode !== undefined && session.mode !== "loopback");
  if (isRemote) {
    return { strategy: "ticket", reason: "mobile_remote_ticket" };
  }
  return { strategy: "cookie", reason: "local_owner_cookie" };
}

export function isWsTicketExpired(
  ticket: Pick<WsTicketResponse, "expiresAt">,
  nowMs = Date.now(),
): boolean {
  const expiresAtMs = Date.parse(ticket.expiresAt);
  return !Number.isFinite(expiresAtMs) || expiresAtMs <= nowMs;
}

export function buildTicketedWsUrl(origin: string, ticket: string): string {
  const base = socketUrl(origin, "/ws");
  const url = new URL(base);
  url.searchParams.set("ticket", ticket);
  return url.toString();
}

export async function fetchRawAuthStatus(
  origin: string,
  signal?: AbortSignal,
): Promise<RealtimeSessionContext> {
  let res: Response;
  try {
    res = await fetch(`${origin}/api/auth/status`, {
      method: "GET",
      credentials: "include",
      headers: { accept: "application/json" },
      ...(signal ? { signal } : {}),
    });
  } catch (err) {
    if (signal?.aborted) throw err;
    throw new ApiRequestError(0, "network", "Can't reach the Nara server");
  }
  if (!res.ok) {
    const payload = (await res.json().catch(() => null)) as {
      error?: string | { code?: string; message?: string };
    } | null;
    const errCode = typeof payload?.error === "string" ? payload.error : payload?.error?.code;
    const errMessage = typeof payload?.error === "string" ? payload.error : payload?.error?.message;
    throw new ApiRequestError(
      res.status,
      errCode ?? (res.status === 404 ? "not_found" : "http_error"),
      errMessage ?? `GET /api/auth/status failed (${res.status})`,
      capabilityDetails(payload),
    );
  }
  const json: unknown = await res.json();
  return RawAuthStatusSchema.parse(json);
}

export async function issueWsTicket(
  origin: string,
  signal?: AbortSignal,
): Promise<WsTicketResponse> {
  let res: Response;
  try {
    res = await fetch(`${origin}/api/auth/ws-ticket`, {
      method: "POST",
      credentials: "include",
      headers: { accept: "application/json" },
      ...(signal ? { signal } : {}),
    });
  } catch (err) {
    if (signal?.aborted) throw err;
    throw new ApiRequestError(0, "network", "Can't reach the Nara server");
  }
  if (!res.ok) {
    const payload = (await res.json().catch(() => null)) as {
      error?: string | { code?: string; message?: string };
    } | null;
    const errCode = typeof payload?.error === "string" ? payload.error : payload?.error?.code;
    const errMessage = typeof payload?.error === "string" ? payload.error : payload?.error?.message;
    throw new ApiRequestError(
      res.status,
      errCode ?? (res.status === 404 ? "not_found" : "http_error"),
      errMessage ?? `POST /api/auth/ws-ticket failed (${res.status})`,
      capabilityDetails(payload),
    );
  }
  const json: unknown = await res.json();
  const parsed = WsTicketResponseSchema.parse(json);
  if (isWsTicketExpired(parsed)) {
    throw new ApiRequestError(401, "ticket_expired", "Issued WebSocket ticket is already expired");
  }
  return parsed;
}

export type WebSocketFactory = (url: string) => WebSocket;

export async function openTicketedRealtimeSocket(
  origin: string,
  signal?: AbortSignal,
  createSocket: WebSocketFactory = (url) => new WebSocket(url),
): Promise<{
  readonly socket: WebSocket;
  readonly expiresInSec: number;
  readonly expiresAt: string;
}> {
  const issued = await issueWsTicket(origin, signal);
  if (signal?.aborted) {
    throw new DOMException("Aborted", "AbortError");
  }
  const url = buildTicketedWsUrl(origin, issued.ticket);
  const socket = createSocket(url);
  return {
    socket,
    expiresInSec: issued.expiresInSec,
    expiresAt: issued.expiresAt,
  };
}

export async function probeTicketedRealtimeConnection(
  origin: string,
  signal?: AbortSignal,
  createSocket: WebSocketFactory = (url) => new WebSocket(url),
  timeoutMs = 8_000,
): Promise<WsTicketProbeResult> {
  const startedAt = Date.now();
  const { socket, expiresInSec, expiresAt } = await openTicketedRealtimeSocket(
    origin,
    signal,
    createSocket,
  );
  return new Promise<WsTicketProbeResult>((resolve, reject) => {
    let settled = false;
    const cleanup = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      socket.onopen = null;
      socket.onerror = null;
      socket.onclose = null;
    };
    const finishError = (err: Error) => {
      if (settled) return;
      settled = true;
      cleanup();
      if (socket.readyState === undefined || socket.readyState <= 1) {
        socket.close();
      }
      reject(err);
    };
    const onAbort = () => {
      finishError(new DOMException("Aborted", "AbortError"));
    };
    const timer = setTimeout(() => {
      finishError(new ApiRequestError(504, "ws_probe_timeout", "Realtime probe timed out"));
    }, timeoutMs);
    signal?.addEventListener("abort", onAbort, { once: true });
    socket.onopen = () => {
      if (settled) return;
      settled = true;
      cleanup();
      if (socket.readyState === undefined || socket.readyState <= 1) {
        socket.close(1000, "probe_complete");
      }
      resolve({
        ok: true,
        expiresInSec,
        expiresAt,
        latencyMs: Math.max(0, Date.now() - startedAt),
      });
    };
    socket.onerror = () => {
      finishError(new ApiRequestError(0, "ws_probe_failed", "Realtime probe connection failed"));
    };
    socket.onclose = (event) => {
      if (settled) return;
      finishError(
        new ApiRequestError(
          event.code === 4001 ? 401 : 0,
          event.reason || "ws_probe_closed",
          `Realtime probe closed (${event.code})`,
        ),
      );
    };
  });
}
