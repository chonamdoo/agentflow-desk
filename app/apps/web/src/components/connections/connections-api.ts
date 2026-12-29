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
import { useConnectionStore } from "@/stores/connection";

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

export type ExternalBotRoomAccessResult =
  | { readonly kind: "accessible"; readonly roomId: string }
  | { readonly kind: "archived"; readonly message: string }
  | { readonly kind: "not_found"; readonly message: string }
  | { readonly kind: "forbidden"; readonly message: string }
  | { readonly kind: "unauthorized"; readonly message: string }
  | { readonly kind: "disconnected"; readonly message: string }
  | { readonly kind: "error"; readonly message: string };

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

async function fetchExternalBotRoomNames(
  signal?: AbortSignal,
): Promise<ReadonlyMap<string, string>> {
  const names = new Map<string, string>();
  if (useConnectionStore.getState().auth === "unauthorized") {
    throw new ConnectionsApiError(401, "unauthorized", "Sign in required");
  }
  const res = await fetch(`${serverOrigin}/api/bots/rooms`, {
    credentials: "include",
    cache: "no-store",
    ...(signal ? { signal } : {}),
  });
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
    throw new ConnectionsApiError(401, "unauthorized", "Sign in required");
  }
  if (!res.ok) {
    throw new ConnectionsApiError(
      res.status,
      `http_${res.status}`,
      `Room list request failed (${res.status})`,
    );
  }
  const raw = await readJsonOrThrow(res);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new ConnectionsApiError(res.status, "invalid_response", "Invalid rooms payload");
  }
  const rooms = (raw as { rooms?: unknown }).rooms;
  if (!Array.isArray(rooms)) {
    return names;
  }
  for (const entry of rooms) {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
    const record = entry as { roomId?: unknown; name?: unknown };
    const id = typeof record.roomId === "string" ? record.roomId.trim() : "";
    const name = typeof record.name === "string" ? record.name.trim() : "";
    if (id && name) {
      names.set(id, name);
    }
  }
  return names;
}

export async function checkExternalBotRoomAccess(
  roomId: string,
  signal?: AbortSignal,
): Promise<ExternalBotRoomAccessResult> {
  const trimmed = roomId.trim();
  if (!trimmed) {
    return {
      kind: "not_found",
      message: "연결된 대화가 없어 열 수 없어요.",
    };
  }
  if (useConnectionStore.getState().auth === "unauthorized") {
    return {
      kind: "unauthorized",
      message: "다시 로그인한 뒤 대화를 열 수 있어요.",
    };
  }
  let res: Response;
  try {
    res = await fetch(`${serverOrigin}/api/bots/rooms/${encodeURIComponent(trimmed)}`, {
      credentials: "include",
      cache: "no-store",
      ...(signal ? { signal } : {}),
    });
  } catch (err) {
    if ((err instanceof DOMException || err instanceof Error) && err.name === "AbortError") {
      throw err;
    }
    return {
      kind: "disconnected",
      message: "서버 연결이 끊겨 대화를 열 수 없어요. 다시 연결한 뒤 시도해 주세요.",
    };
  }
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
    return {
      kind: "unauthorized",
      message: "다시 로그인한 뒤 대화를 열 수 있어요.",
    };
  }
  if (res.status === 403) {
    return {
      kind: "forbidden",
      message: "이 대화에 접근할 권한이 없어요.",
    };
  }
  if (res.status === 404) {
    return {
      kind: "not_found",
      message: "연결된 대화를 찾을 수 없어요. 삭제됐거나 이동했을 수 있어요.",
    };
  }
  if (!res.ok) {
    return {
      kind: "error",
      message: "대화 정보를 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
    };
  }
  let raw: unknown;
  try {
    raw = await readJsonOrThrow(res);
  } catch {
    return {
      kind: "error",
      message: "대화 정보를 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
    };
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return {
      kind: "error",
      message: "대화 정보를 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
    };
  }
  const record = raw as Record<string, unknown>;
  const room =
    record.room && typeof record.room === "object" && !Array.isArray(record.room)
      ? (record.room as Record<string, unknown>)
      : record;
  const resolvedRoomId = typeof room.roomId === "string" ? room.roomId.trim() : "";
  if (!resolvedRoomId) {
    return {
      kind: "error",
      message: "대화 정보를 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.",
    };
  }
  if (resolvedRoomId !== trimmed) {
    return {
      kind: "not_found",
      message: "연결된 대화를 찾을 수 없어요. 삭제됐거나 이동했을 수 있어요.",
    };
  }
  const roomState = typeof room.state === "string" ? room.state.trim().toUpperCase() : "";
  const isArchived =
    roomState === "ARCHIVED" ||
    (typeof room.archivedAt === "number" && room.archivedAt > 0) ||
    (typeof room.archivedAt === "string" && room.archivedAt.trim().length > 0);
  if (isArchived) {
    return {
      kind: "archived",
      message: "끝난 대화라 열 수 없어요.",
    };
  }
  return { kind: "accessible", roomId: resolvedRoomId };
}

export const externalBotRoomNamesQuery = queryOptions({
  queryKey: ["external-bots", "room-names"],
  queryFn: ({ signal }) => fetchExternalBotRoomNames(signal),
  retry: false,
});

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
