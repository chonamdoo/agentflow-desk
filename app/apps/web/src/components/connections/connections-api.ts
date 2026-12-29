import {
  type ConnectionsCapabilitiesResponse,
  ConnectionsCapabilitiesResponseSchema,
  type ExternalPairedBot,
  ExternalPairedBotsListResponseSchema,
  type ExternalPairedBotSecurityLocks,
  type IssueExternalBotPairingCodeRequest,
  IssueExternalBotPairingCodeRequestSchema,
  type IssueExternalBotPairingCodeResponse,
  IssueExternalBotPairingCodeResponseSchema,
  type PairExternalBotRequest,
  PairExternalBotRequestSchema,
  PairExternalBotResponseSchema,
  RevokeExternalBotResponseSchema,
} from "@codeden/contracts";
import { queryOptions } from "@tanstack/react-query";
import { serverOrigin } from "@/lib/api";

export class ConnectionsApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "ConnectionsApiError";
    this.status = status;
    this.code = code;
  }
}

export type ExternalPairedBotsLoadResult =
  | { readonly kind: "ok"; readonly bots: readonly ExternalPairedBot[] }
  | { readonly kind: "feature_disabled"; readonly message: string }
  | { readonly kind: "owner_required"; readonly message: string }
  | { readonly kind: "unavailable"; readonly message: string };

export interface PairExternalBotSummary {
  readonly botId: string;
  readonly pairingEpoch: number;
  readonly accessExpiresAtMs: number;
  readonly refreshExpiresAtMs: number;
  readonly writeMode: "read_only";
  readonly toolPolicy: "no_tools";
  readonly hostAccess: "no_host_access";
  readonly securityLocks: ExternalPairedBotSecurityLocks;
}

function readErrorEnvelope(data: unknown): { code: string | null; message: string | null } {
  if (!data || typeof data !== "object") return { code: null, message: null };
  const error = (data as { error?: unknown }).error;
  if (!error || typeof error !== "object") return { code: null, message: null };
  const record = error as { code?: unknown; message?: unknown };
  return {
    code: typeof record.code === "string" ? record.code : null,
    message: typeof record.message === "string" ? record.message : null,
  };
}

async function readJsonOrThrow(res: Response): Promise<unknown> {
  const text = await res.text();
  if (!text) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Empty JSON response");
  }
  try {
    return JSON.parse(text) as unknown;
  } catch {
    throw new ConnectionsApiError(res.status, "invalid_response", "Malformed JSON response");
  }
}

async function readErrorEnvelopeSafely(
  res: Response,
): Promise<{ code: string | null; message: string | null }> {
  try {
    const text = await res.text();
    if (!text) return { code: null, message: null };
    return readErrorEnvelope(JSON.parse(text));
  } catch {
    return { code: null, message: null };
  }
}

async function fetchConnectionsCapabilities(
  signal?: AbortSignal,
): Promise<ConnectionsCapabilitiesResponse | null> {
  const res = await fetch(`${serverOrigin}/api/connections/capabilities`, {
    credentials: "include",
    ...(signal ? { signal } : {}),
  });
  if (res.status === 404) {
    return null;
  }
  if (!res.ok) {
    const env = await readErrorEnvelopeSafely(res);
    throw new ConnectionsApiError(
      res.status,
      env.code ?? `http_${res.status}`,
      env.message ?? `Request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  const parsed = ConnectionsCapabilitiesResponseSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ConnectionsApiError(
      res.status,
      "invalid_response",
      "Invalid connections capabilities payload",
    );
  }
  return parsed.data;
}

async function fetchExternalPairedBots(
  signal?: AbortSignal,
): Promise<ExternalPairedBotsLoadResult> {
  const res = await fetch(`${serverOrigin}/api/external-bots`, {
    credentials: "include",
    ...(signal ? { signal } : {}),
  });
  if (res.status === 404) {
    return {
      kind: "unavailable",
      message: "이 서버 버전에서는 외부 봇 연결 API를 아직 지원하지 않아요.",
    };
  }
  if (!res.ok) {
    const env = await readErrorEnvelopeSafely(res);
    if (res.status === 403 && env.code === "feature_disabled") {
      return {
        kind: "feature_disabled",
        message: "외부 봇 연결 기능이 아직 꺼져 있어요.",
      };
    }
    if (res.status === 403 && env.code === "local_confirmation_required") {
      return {
        kind: "owner_required",
        message: "이 기기에서 직접 연 관리자 화면에서만 외부 봇을 관리할 수 있어요.",
      };
    }
    throw new ConnectionsApiError(
      res.status,
      env.code ?? `http_${res.status}`,
      env.message ?? `Request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  const parsed = ExternalPairedBotsListResponseSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Invalid external bots payload");
  }
  return { kind: "ok", bots: parsed.data.bots };
}

export async function issueExternalBotPairingCode(
  input: IssueExternalBotPairingCodeRequest,
): Promise<IssueExternalBotPairingCodeResponse> {
  const req = IssueExternalBotPairingCodeRequestSchema.safeParse(input);
  if (!req.success) {
    throw new ConnectionsApiError(
      400,
      "validation_failed",
      req.error.issues[0]?.message ?? "Invalid pairing code request",
    );
  }
  const body = req.data;
  const res = await fetch(`${serverOrigin}/api/external-bots/pairing-codes`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    const env = await readErrorEnvelopeSafely(res);
    throw new ConnectionsApiError(
      res.status,
      env.code ?? `http_${res.status}`,
      env.message ?? `Request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  const parsed = IssueExternalBotPairingCodeResponseSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Invalid pairing code payload");
  }
  return parsed.data;
}

export async function pairExternalBot(
  input: PairExternalBotRequest,
): Promise<PairExternalBotSummary> {
  const req = PairExternalBotRequestSchema.safeParse(input);
  if (!req.success) {
    throw new ConnectionsApiError(
      400,
      "validation_failed",
      req.error.issues[0]?.message ?? "Invalid pairing request",
    );
  }
  const body = req.data;
  const res = await fetch(`${serverOrigin}/api/external-bots/pair`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    const env = await readErrorEnvelopeSafely(res);
    throw new ConnectionsApiError(
      res.status,
      env.code ?? `http_${res.status}`,
      env.message ?? `Request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  const parsed = PairExternalBotResponseSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Invalid pairing response");
  }
  return {
    botId: parsed.data.botId,
    pairingEpoch: parsed.data.pairingEpoch,
    accessExpiresAtMs: parsed.data.accessExpiresAtMs,
    refreshExpiresAtMs: parsed.data.refreshExpiresAtMs,
    writeMode: parsed.data.writeMode,
    toolPolicy: parsed.data.toolPolicy,
    hostAccess: parsed.data.hostAccess,
    securityLocks: parsed.data.securityLocks,
  };
}

export async function revokeExternalBot(botId: string): Promise<ExternalPairedBot> {
  const res = await fetch(`${serverOrigin}/api/external-bots/${encodeURIComponent(botId)}/revoke`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({}),
  });
  if (!res.ok) {
    const env = await readErrorEnvelopeSafely(res);
    throw new ConnectionsApiError(
      res.status,
      env.code ?? `http_${res.status}`,
      env.message ?? `Request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  const parsed = RevokeExternalBotResponseSchema.safeParse(raw);
  if (!parsed.success) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Invalid revoke response");
  }
  return parsed.data.bot;
}

export const connectionsCapabilitiesQuery = queryOptions({
  queryKey: ["connections", "capabilities"],
  queryFn: ({ signal }) => fetchConnectionsCapabilities(signal),
  retry: false,
});

export const externalPairedBotsQuery = queryOptions({
  queryKey: ["external-bots"],
  queryFn: ({ signal }) => fetchExternalPairedBots(signal),
  retry: false,
});
